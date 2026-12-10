package app.syncden.core

import android.util.Log
import app.syncden.contract.EventKind
import app.syncden.contract.SyncActivity
import app.syncden.contract.SyncState
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.transformLatest
import kotlinx.coroutines.launch

/**
 * Whether the core has sync work in hand, for the periodic worker and the
 * transfer service. [state] is read on every resync and replaced by every
 * `sync:activity-changed`; it is `null` while no run answers.
 */
class SyncActivityWatch(private val core: CoreHost, scope: CoroutineScope) {
    private val mutableState = MutableStateFlow<SyncState?>(null)
    val state: StateFlow<SyncState?> = mutableState.asStateFlow()

    init {
        // Subscribed before any core starts, so no run's hello is missed.
        scope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events.collect { event ->
                when {
                    event is StreamEvent.Resync -> read()
                    event is StreamEvent.Core && event.kind == EventKind.SyncActivityChanged ->
                        event.payloadAs(SyncActivity.serializer())?.let { publish(it.state) } ?: read()
                }
            }
        }
        scope.launch {
            core.running.collect { running -> if (!running) mutableState.value = null }
        }
    }

    /**
     * Suspend until the core has had no sync work it can do: idle for
     * [IDLE_QUIET], or stalled for [STALLED_QUIET] ([settledFor]).
     */
    suspend fun awaitSettled(): SyncState = state.settledFor(IDLE_QUIET, STALLED_QUIET)

    private suspend fun read() {
        val activity =
            try {
                core.ipc.syncActivity()
            } catch (e: IpcException) {
                unread(e)
            } catch (e: CoreException) {
                unread(e)
            } catch (e: InternalException) {
                unread(e)
            }
        publish(activity?.state)
    }

    /** A stopping run's last answer is not kept: nothing answers any more. */
    private fun publish(state: SyncState?) {
        mutableState.value = if (core.running.value) state else null
    }

    private fun unread(e: Exception): SyncActivity? {
        Log.w(TAG, "sync activity read failed: ${e.message}")
        return null
    }

    companion object {
        private const val TAG = "SyncdenActivity"

        /**
         * How long idle must hold: long enough to cover the moment between a
         * sync request and the core's push that it is busy.
         */
        val IDLE_QUIET = 3.seconds

        /**
         * How long stalled must hold. The core reads offline after one failed
         * relay poll or a route dropping (a Wi-Fi to cellular handover), and
         * checks again within 30 s while the network reads down; letting go
         * sooner would leave a blip's transfers to the next period.
         */
        val STALLED_QUIET = 30.seconds
    }
}

/**
 * Suspend until the core has had no sync work it can do: idle for
 * [idleQuiet], or stalled with the relay out of reach for [stalledQuiet].
 * Any other answer inside the window starts it again.
 *
 * @return the state that held for the whole window.
 */
@OptIn(ExperimentalCoroutinesApi::class)
suspend fun Flow<SyncState?>.settledFor(idleQuiet: Duration, stalledQuiet: Duration): SyncState =
    transformLatest { current ->
        val quiet = when (current) {
            SyncState.Idle -> idleQuiet
            SyncState.Stalled -> stalledQuiet
            SyncState.Busy, null -> return@transformLatest
        }
        delay(quiet)
        emit(current)
    }.first()
