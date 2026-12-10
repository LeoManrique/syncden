package app.syncden.sync

import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.lifecycle.ProcessLifecycleOwner
import androidx.lifecycle.lifecycleScope
import app.syncden.SyncdenApp
import app.syncden.core.CoreHost
import kotlin.time.Duration
import kotlin.time.Duration.Companion.hours
import kotlin.time.TimeSource
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Keeps sync going with the app closed: a `dataSync` foreground service,
 * started by [TransferKeeper], that stops once sync has settled after its
 * latest start, or [KEEP_AT_MOST] after it. Each start brings a core hold
 * that the service releases when it ends.
 */
class TransferService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var keeping: Job? = null

    // Main thread only, as service callbacks are.
    private var latestStart = 0
    private var latestStartAt = TimeSource.Monotonic.markNow()
    private var holds = 0

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Within seconds of the start, or Android ends the app.
        ServiceCompat.startForeground(
            this,
            TransferNotification.ID,
            TransferNotification.build(this),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
        )
        holds++
        latestStart = startId
        latestStartAt = TimeSource.Monotonic.markNow()
        if (keeping == null) keeping = scope.launch { keepGoing() }
        // Not restarted after Android kills it: the next open or period resumes.
        return START_NOT_STICKY
    }

    private suspend fun keepGoing() {
        val activity = (application as SyncdenApp).syncActivity
        while (true) {
            val left = KEEP_AT_MOST - latestStartAt.elapsedNow()
            if (left <= Duration.ZERO) {
                Log.i(TAG, "still busy $KEEP_AT_MOST after the latest start; stopping")
                stopSelf()
                return
            }
            val settled = withTimeoutOrNull(left) { activity.awaitSettled() }
            // A start that came in meanwhile keeps the service going.
            if (settled != null && stopSelfResult(latestStart)) {
                Log.i(TAG, "transfers settled ($settled); stopping")
                return
            }
        }
    }

    /** Android's daily allowance for `dataSync` ran out: stop now, as it requires. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.w(TAG, "the daily foreground allowance ran out; stopping")
        stopSelf()
    }

    override fun onDestroy() {
        scope.cancel()
        // On the process's scope, so the releases outlive this service.
        val core = (application as SyncdenApp).core
        val held = holds
        ProcessLifecycleOwner.get().lifecycleScope.launch {
            repeat(held) { core.release(CoreHost.Holder.Transfers) }
        }
        super.onDestroy()
    }

    private companion object {
        const val TAG = "SyncdenTransfers"

        /** The longest the service keeps the process alive after its latest start. */
        val KEEP_AT_MOST = 1.hours
    }
}
