package app.syncden.ui

import android.app.Activity
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.auth.GoogleSignIn
import app.syncden.auth.GoogleSignInException
import app.syncden.contract.DeviceLimitDetail
import app.syncden.contract.EventKind
import app.syncden.contract.IdTokenSignIn
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.core.StreamEvent
import app.syncden.storage.AllFilesAccessMissingException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** Whether the core holds a signed-in account, as the gate shows it. */
sealed interface AccountState {
    data object Checking : AccountState

    /** The core could not start or answer; nothing past the gate would work. */
    data class Failed(val message: String) : AccountState

    data class SignedOut(val signIn: SignInState = SignInState()) : AccountState

    /** Signed in as [email]. */
    data class SignedIn(val email: String, val signOut: SignOutState = SignOutState()) : AccountState
}

/**
 * The sign-in screen: [inFlight] while a sign-in is out, [deviceLimit] when
 * the account has no room for this phone, [error] when it failed.
 */
data class SignInState(
    val inFlight: Boolean = false,
    val deviceLimit: DeviceLimitDetail? = null,
    val error: String? = null,
)

/** The sign-out: [inFlight] while it is out, [error] when the core refused it. */
data class SignOutState(
    val inFlight: Boolean = false,
    val error: String? = null,
)

/**
 * The account gate's state: starts the core, reads whether it is signed in,
 * and reads it again on `auth:changed` and on a resync. Signing in hands a
 * Google ID token carrying the core's challenge nonce to the core.
 */
class AccountViewModel(private val core: CoreHost, private val google: GoogleSignIn) : ViewModel() {
    private val mutableState = MutableStateFlow<AccountState>(AccountState.Checking)
    val state: StateFlow<AccountState> = mutableState.asStateFlow()

    init {
        // Subscribed before the core starts, so its hello is not missed.
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events.collect { event ->
                if (event is StreamEvent.Resync || (event is StreamEvent.Core && event.kind == EventKind.AuthChanged)) {
                    refresh()
                }
            }
        }
        viewModelScope.launch { start() }
    }

    /** Start the core again after a failure and read the account. One retry at a time. */
    fun retry() {
        if (mutableState.value !is AccountState.Failed) return
        mutableState.value = AccountState.Checking
        viewModelScope.launch { start() }
    }

    /**
     * Sign in with the Google account the user picks. Credential Manager shows
     * its chooser over [activity]; the view model never keeps it.
     */
    fun signIn(activity: Activity) {
        val current = mutableState.value
        if (current !is AccountState.SignedOut || current.signIn.inFlight) return
        updateSignIn { SignInState(inFlight = true) }
        viewModelScope.launch {
            val outcome =
                try {
                    val challenge = core.ipc.idTokenChallenge()
                    val idToken = google.idToken(activity, challenge.server_client_id, challenge.nonce)
                    if (idToken == null) {
                        SignInState()
                    } else {
                        val answer = core.ipc.signInWithIdToken(IdTokenSignIn(idToken, challenge.nonce))
                        answer.device_limit?.let { SignInState(deviceLimit = it) }
                            ?: run {
                                // Signed in: read the account now rather than wait for
                                // auth:changed, so the button stays busy until the gate opens.
                                refresh()
                                SignInState()
                            }
                    }
                } catch (e: GoogleSignInException) {
                    SignInState(error = PhoneCopy.GOOGLE_SIGN_IN_FAILED + e.message)
                } catch (e: IpcException) {
                    SignInState(error = PhoneCopy.couldNot(PhoneCopy.SIGN_IN, e.message))
                } catch (e: CoreException) {
                    SignInState(error = PhoneCopy.couldNot(PhoneCopy.SIGN_IN, e.message))
                } catch (e: InternalException) {
                    SignInState(error = PhoneCopy.couldNot(PhoneCopy.SIGN_IN, e.message))
                }
            updateSignIn { outcome }
        }
    }

    /** Sign out: the core forgets the account, and so does Credential Manager. */
    fun signOut() {
        val current = mutableState.value
        if (current !is AccountState.SignedIn || current.signOut.inFlight) return
        updateSignOut { SignOutState(inFlight = true) }
        viewModelScope.launch {
            val error = failureOf { core.ipc.logout() }?.let { PhoneCopy.couldNot(PhoneCopy.SIGN_OUT, it) }
            if (error == null) {
                google.forget()
                refresh()
            }
            // After a failed sign-out the gate stays open and Account shows why.
            updateSignOut { SignOutState(error = error) }
        }
    }

    /** A failed open of the web dashboard, shown on the sign-in card as a failed sign-in is. */
    fun dashboardFailed(reason: String) {
        updateSignIn { it.copy(error = PhoneCopy.couldNot(PhoneCopy.OPEN_DASHBOARD, reason)) }
    }

    /**
     * The web dashboard's Devices page, where a device slot is freed: under
     * the relay the core is pinned to, or the managed relay when its status
     * can't be read.
     */
    suspend fun dashboardDevicesUrl(): String {
        val relayUrl =
            try {
                core.ipc.relay().relay_url
            } catch (e: IpcException) {
                ""
            } catch (e: CoreException) {
                ""
            } catch (e: InternalException) {
                ""
            }
        return dashboardUrl(relayUrl, DashboardPage.Devices)
    }

    private suspend fun start() {
        try {
            core.ensureRunning()
        } catch (e: CoreException) {
            mutableState.value = AccountState.Failed(e.message ?: PhoneCopy.CORE_NOT_STARTED)
            return
        } catch (e: InternalException) {
            mutableState.value = AccountState.Failed(e.message ?: PhoneCopy.CORE_NOT_STARTED)
            return
        } catch (e: AllFilesAccessMissingException) {
            mutableState.value = AccountState.Failed(e.message ?: PhoneCopy.ALL_FILES_MISSING)
            return
        }
        // A core that was already running sends no hello to this screen.
        refresh()
    }

    private suspend fun refresh() {
        val auth =
            try {
                core.ipc.auth()
            } catch (e: IpcException) {
                failIfUnknown(e.message ?: PhoneCopy.NO_ANSWER)
                return
            } catch (e: CoreException) {
                // Not running yet: the start in progress reads the account once it is.
                return
            } catch (e: InternalException) {
                failIfUnknown(e.message ?: PhoneCopy.CORE_FAILED_ANSWERING)
                return
            }
        mutableState.update { current ->
            when {
                // A sign-out in flight keeps its screen state.
                auth.authenticated ->
                    (current as? AccountState.SignedIn)?.copy(email = auth.email) ?: AccountState.SignedIn(auth.email)
                // A sign-in in flight keeps its screen state.
                current is AccountState.SignedOut -> current
                else -> AccountState.SignedOut()
            }
        }
    }

    /**
     * A read that failed before the account was ever known fails the gate. Once
     * it is known, one failed read changes nothing: the next `auth:changed` or
     * resync reads it again.
     */
    private fun failIfUnknown(message: String) {
        mutableState.update { current ->
            if (current == AccountState.Checking) AccountState.Failed(message) else current
        }
    }

    private fun updateSignIn(change: (SignInState) -> SignInState) {
        mutableState.update { current ->
            when (current) {
                is AccountState.SignedOut -> current.copy(signIn = change(current.signIn))
                else -> current
            }
        }
    }

    private fun updateSignOut(change: (SignOutState) -> SignOutState) {
        mutableState.update { current ->
            when (current) {
                is AccountState.SignedIn -> current.copy(signOut = change(current.signOut))
                else -> current
            }
        }
    }

    companion object {
        val Factory = viewModelFactory {
            initializer {
                val app = this[APPLICATION_KEY] as SyncdenApp
                AccountViewModel(app.core, GoogleSignIn(app))
            }
        }
    }
}
