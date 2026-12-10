package app.syncden.core

import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import app.syncden.storage.AllFilesAccessMissingException
import app.syncden.sync.TransferKeeper
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * Holds the core for the screens while the app is visible, and syncs every
 * folder on each return to a core that was already running. Observe the
 * process lifecycle with it, not an activity's. On leaving, [transfers] may
 * start the transfer service before the screens let go of the core.
 */
class ForegroundSync(
    private val core: CoreHost,
    private val transfers: TransferKeeper,
    private val scope: CoroutineScope,
) : DefaultLifecycleObserver {
    override fun onStart(owner: LifecycleOwner) {
        transfers.onVisible()
        scope.launch { holdForScreens() }
    }

    override fun onStop(owner: LifecycleOwner) {
        scope.launch {
            transfers.onLeaving()
            core.release(CoreHost.Holder.Screens)
        }
    }

    private suspend fun holdForScreens() {
        val booted =
            try {
                core.hold(CoreHost.Holder.Screens)
            } catch (e: AllFilesAccessMissingException) {
                return
            } catch (e: CoreException) {
                return notSynced("the core start", e)
            } catch (e: InternalException) {
                return notSynced("the core start", e)
            }
        if (!booted) syncEveryFolder(core, TAG)
    }

    /** Nothing to show: the screens report a core that would not start. */
    private fun notSynced(what: String, e: Exception) {
        Log.w(TAG, "foreground sync of $what failed: ${e.message}")
    }

    private companion object {
        const val TAG = "SyncdenForeground"
    }
}
