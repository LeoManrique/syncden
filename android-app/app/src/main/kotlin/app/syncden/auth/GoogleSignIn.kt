package app.syncden.auth

import android.app.Activity
import android.content.Context
import android.content.MutableContextWrapper
import android.util.Log
import androidx.credentials.ClearCredentialStateRequest
import androidx.credentials.CredentialManager
import androidx.credentials.CustomCredential
import androidx.credentials.GetCredentialRequest
import androidx.credentials.exceptions.ClearCredentialException
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.NoCredentialException
import com.google.android.libraries.identity.googleid.GetSignInWithGoogleOption
import com.google.android.libraries.identity.googleid.GoogleIdTokenCredential
import com.google.android.libraries.identity.googleid.GoogleIdTokenParsingException

/** Google gave no ID token; the message says why, for the sign-in screen. */
class GoogleSignInException(message: String, cause: Throwable? = null) : Exception(message, cause)

/**
 * Sign in with Google through Credential Manager: the account chooser, then
 * an ID token for the core to open its relay session with. Google gives an
 * app no refresh token this way, and the app needs none: the relay renews
 * the session from then on.
 */
class GoogleSignIn(context: Context) {
    private val credentials = CredentialManager.create(context.applicationContext)

    /**
     * An ID token issued for [serverClientId] (the relay's web client) and
     * carrying [nonce], for the account the user picks in the chooser shown
     * over [activity]. `null` when the user closed the chooser.
     *
     * @throws GoogleSignInException when Google gave no token.
     */
    suspend fun idToken(activity: Activity, serverClientId: String, nonce: String): String? {
        val option = GetSignInWithGoogleOption.Builder(serverClientId).setNonce(nonce).build()
        val request = GetCredentialRequest.Builder().addCredentialOption(option).build()
        // Credential Manager may keep the context it was given past the call:
        // it gets a wrapper, pointed back at the application once the call ends,
        // so the activity is not leaked.
        val host = MutableContextWrapper(activity)
        val response =
            try {
                credentials.getCredential(host, request)
            } catch (e: GetCredentialCancellationException) {
                return null
            } catch (e: NoCredentialException) {
                throw GoogleSignInException("add a Google account to this phone first", e)
            } catch (e: GetCredentialException) {
                throw GoogleSignInException(e.message ?: "Credential Manager gave no reason", e)
            } finally {
                host.baseContext = activity.applicationContext
            }
        val credential = response.credential
        if (credential !is CustomCredential || credential.type != GoogleIdTokenCredential.TYPE_GOOGLE_ID_TOKEN_CREDENTIAL) {
            throw GoogleSignInException("Google answered with a credential of another kind")
        }
        return try {
            GoogleIdTokenCredential.createFrom(credential.data).idToken
        } catch (e: GoogleIdTokenParsingException) {
            throw GoogleSignInException("Google's answer could not be read", e)
        }
    }

    /**
     * Forget the account Credential Manager signed in with, after the core
     * signed out. Best-effort: the core is already signed out either way.
     */
    suspend fun forget() {
        try {
            credentials.clearCredentialState(ClearCredentialStateRequest())
        } catch (e: ClearCredentialException) {
            Log.w(TAG, "Credential Manager could not forget the account", e)
        }
    }

    private companion object {
        const val TAG = "SyncdenSignIn"
    }
}
