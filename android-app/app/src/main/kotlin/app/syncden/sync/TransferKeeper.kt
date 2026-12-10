package app.syncden.sync

import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.content.ContextCompat
import app.syncden.contract.SyncState
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.SyncActivityWatch
import app.syncden.storage.AllFilesAccessMissingException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Starts the transfer service while the app is visible and sync turns busy,
 * and once more as it leaves, since Android refuses a background start. Each
 * start takes a [CoreHost.Holder.Transfers] hold first, which the service
 * releases when it ends, or which is released at once if Android refuses the start.
 */
class TransferKeeper(
    private val context: Context,
    private val core: CoreHost,
    private val activity: SyncActivityWatch,
    private val scope: CoroutineScope,
) {
    private var whileVisible: Job? = null

    /** The app became visible: start the service each time sync turns busy. */
    fun onVisible() {
        whileVisible?.cancel()
        whileVisible = scope.launch {
            activity.state.filter { it == SyncState.Busy }.collect { keepGoing() }
        }
    }

    /**
     * The app is leaving: stop following, and start the service if sync is
     * busy now. Returns once the service holds the core, so the caller may
     * let go of its own hold.
     */
    suspend fun onLeaving() {
        whileVisible?.cancel()
        whileVisible = null
        if (activity.state.value == SyncState.Busy) keepGoing()
    }

    private suspend fun keepGoing() {
        withContext(NonCancellable) { holdAndStart() }
    }

    private suspend fun holdAndStart() {
        try {
            core.hold(CoreHost.Holder.Transfers)
        } catch (e: AllFilesAccessMissingException) {
            return
        } catch (e: CoreException) {
            return notKept(e)
        } catch (e: InternalException) {
            return notKept(e)
        }
        try {
            ContextCompat.startForegroundService(context, Intent(context, TransferService::class.java))
        } catch (e: IllegalStateException) {
            // ForegroundServiceStartNotAllowedException: the app is no longer
            // allowed to start one.
            notKept(e)
            core.release(CoreHost.Holder.Transfers)
        }
    }

    private fun notKept(e: Exception) {
        Log.w(TAG, "transfers not kept going: ${e.message}")
    }

    private companion object {
        const val TAG = "SyncdenTransfers"
    }
}
