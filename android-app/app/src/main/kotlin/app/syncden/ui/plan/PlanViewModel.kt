package app.syncden.ui.plan

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.ContractPolicy
import app.syncden.contract.EventKind
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.core.StreamEvent
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.consumeEach
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.launch

/**
 * The account's plan and usage from `GET /api/billing/me`, read only while
 * the signed-in app is in front ([watch]): at once, every
 * [ContractPolicy.billingPollInterval], on every resync, and when the relay
 * connection or the account changes. A failed read keeps the last plan;
 * [forget] drops it at sign-out.
 */
class PlanViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow(PlanState())
    val state: StateFlow<PlanState> = mutableState.asStateFlow()

    private val wake = Channel<Unit>(Channel.CONFLATED)

    private var watchers = 0
    private var poll: Job? = null

    // Moves at every [forget], so a read out then never lands.
    private var epoch = 0

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events
                .onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
                .collect { event ->
                    val reason = event is StreamEvent.Resync || (event is StreamEvent.Core && event.kind in RELOADED_BY)
                    if (reason && watchers > 0) reload()
                }
        }
        viewModelScope.launch {
            wake.consumeEach { read() }
        }
    }

    /** The signed-in app came to the front: read now, then on the poll. */
    fun watch() {
        watchers += 1
        if (poll != null) return
        poll = viewModelScope.launch {
            while (true) {
                reload()
                delay(ContractPolicy.billingPollInterval)
            }
        }
    }

    /** The app left the front; the last watcher stops the poll. */
    fun unwatch() {
        watchers = (watchers - 1).coerceAtLeast(0)
        if (watchers > 0) return
        poll?.cancel()
        poll = null
    }

    /** Signed out: the account's plan is no longer this user's to show. */
    fun forget() {
        epoch += 1
        mutableState.value = PlanState()
    }

    private fun reload() {
        wake.trySend(Unit)
    }

    private suspend fun read() {
        // A reason queued just before the app stopped watching asks nothing.
        if (watchers == 0) return
        val asked = epoch
        try {
            val me = core.ipc.billingMe()
            if (asked == epoch) mutableState.value = PlanState(me = me, loaded = true)
        } catch (e: IpcException) {
            unread(asked, e)
        } catch (e: CoreException) {
            unread(asked, e)
        } catch (e: InternalException) {
            unread(asked, e)
        }
    }

    private fun unread(asked: Int, e: Exception) {
        Log.w(TAG, "plan read failed: ${e.message}")
        val detail = e.message?.takeIf { it.isNotEmpty() } ?: e.toString()
        if (asked == epoch) mutableState.value = mutableState.value.copy(error = detail, loaded = true)
    }

    companion object {
        private const val TAG = "SyncdenPlan"

        private val RELOADED_BY = setOf(EventKind.RelayStatusChanged, EventKind.AuthChanged)

        val Factory = viewModelFactory {
            initializer { PlanViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
