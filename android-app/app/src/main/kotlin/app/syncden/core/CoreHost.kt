package app.syncden.core

import android.util.Log
import app.syncden.storage.AllFilesAccess
import app.syncden.storage.AllFilesAccessMissingException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * The process's single core run, shared by every [Holder]: the first hold
 * boots it and the last release stops it. One lock orders starts and stops on
 * the IO dispatcher, and a hold completes even if its caller is cancelled, so
 * such a caller must still release it. [allFilesAccess] is checked before every start.
 */
class CoreHost(
    private val runtime: CoreRuntime,
    private val allFilesAccess: () -> Boolean = { AllFilesAccess.isGranted },
) {
    /**
     * What keeps the core running. A [counted] holder holds once per
     * [hold] and lets go once per [release]; any other holds at most once,
     * however many times it asks.
     */
    enum class Holder(val counted: Boolean) {
        /** The app is visible. */
        Screens(counted = false),

        /** The periodic worker is syncing. */
        Worker(counted = false),

        /**
         * The transfer service is keeping sync going in the background: one
         * hold per start of the service, so a service stopping as the next
         * one is started never lets go of the next one's hold.
         */
        Transfers(counted = true),
    }

    /** The run's event feed; every start hands it to the core. */
    val events = EventStream()

    /** The IPC routes, answered in process by the core's own router. */
    val ipc = IpcClient()

    private val lifecycle = Mutex()

    // Each holder's holds. Guarded by [lifecycle].
    private val holds = mutableMapOf<Holder, Int>()

    private val mutableRunning = MutableStateFlow(false)

    /**
     * Whether a run this host started is active: turns `true` once calls can
     * be made, and `false` as soon as a stop begins.
     */
    val running: StateFlow<Boolean> = mutableRunning.asStateFlow()

    /** Whether a run is active: a screen opening now gets no resync of its own. */
    val isRunning: Boolean
        get() = runtime.isRunning()

    /**
     * Hold the core for [holder], booting it unless it is running, and
     * return once calls can be made. Holding it again changes nothing.
     *
     * @return whether this call booted the core: a boot walks and pulls every
     *   folder by itself.
     * @throws AllFilesAccessMissingException when All files access is not allowed.
     * @throws CoreException.StartFailed with the whole cause chain; [holder]
     *   then holds nothing.
     */
    suspend fun hold(holder: Holder): Boolean =
        lifecycle.withLock {
            withContext(NonCancellable) {
                if (!allFilesAccess()) throw AllFilesAccessMissingException()
                val booted = !runtime.isRunning()
                if (booted) withContext(Dispatchers.IO) { runtime.start(events) }
                holds[holder] = if (holder.counted) (holds[holder] ?: 0) + 1 else 1
                mutableRunning.value = true
                if (booted) Log.i(TAG, "core started for $holder")
                booted
            }
        }

    /**
     * Let go of one of [holder]'s holds; the last hold to go stops the core,
     * and returns once it has stopped. Releasing a holder that holds nothing
     * changes nothing.
     */
    suspend fun release(holder: Holder) {
        lifecycle.withLock {
            withContext(NonCancellable) {
                val count = holds[holder] ?: return@withContext
                if (count > 1) holds[holder] = count - 1 else holds.remove(holder)
                if (holds.isNotEmpty() || !runtime.isRunning()) return@withContext
                mutableRunning.value = false
                withContext(Dispatchers.IO) { runtime.stop() }
                Log.i(TAG, "core stopped: $holder was its last holder")
            }
        }
    }

    /**
     * Hold the core for the screens: what a screen calls before its first
     * read. The screens' hold ends when the app leaves the foreground
     * ([ForegroundSync]).
     *
     * @throws AllFilesAccessMissingException when All files access is not allowed.
     * @throws CoreException.StartFailed with the whole cause chain.
     */
    suspend fun ensureRunning() {
        hold(Holder.Screens)
    }

    private companion object {
        const val TAG = "SyncdenCore"
    }
}
