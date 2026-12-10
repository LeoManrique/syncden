package app.syncden.sync

import android.content.Context
import android.util.Log
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import app.syncden.SyncdenApp
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.syncEveryFolder
import app.syncden.storage.AllFilesAccessMissingException
import java.util.concurrent.TimeUnit
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * The periodic background sync: about every [PERIOD_MINUTES], with a network
 * and a battery that is not low, a run holds the core, syncs every folder and
 * lets go once sync has settled or [SETTLE_BUDGET] has passed. A run that
 * cannot start the core still succeeds; the next period tries again.
 */
class PeriodicSyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val app = applicationContext as SyncdenApp
        // The hold is inside the try: one cancelled while the core boots is
        // still recorded, and must be let go of too.
        try {
            val booted =
                try {
                    app.core.hold(CoreHost.Holder.Worker)
                } catch (e: AllFilesAccessMissingException) {
                    return nothingToDo("All files access is not allowed")
                } catch (e: CoreException) {
                    return nothingToDo("the core would not start: ${e.message}")
                } catch (e: InternalException) {
                    return nothingToDo("the core would not start: ${e.message}")
                }
            if (!booted) syncEveryFolder(app.core, TAG)
            val settled = withTimeoutOrNull(SETTLE_BUDGET) { app.syncActivity.awaitSettled() }
            Log.i(TAG, "periodic sync ended: ${settled ?: "still busy after $SETTLE_BUDGET"}")
        } finally {
            // Let go even when Android stops the run: a held core never stops.
            // A hold that failed holds nothing, so this changes nothing then.
            withContext(NonCancellable) { app.core.release(CoreHost.Holder.Worker) }
        }
        return Result.success()
    }

    private fun nothingToDo(why: String): Result {
        Log.i(TAG, "periodic sync skipped: $why")
        return Result.success()
    }

    companion object {
        private const val TAG = "SyncdenPeriodic"

        /** The unique name of the one periodic request. */
        private const val WORK_NAME = "periodic-sync"

        /** WorkManager's shortest period. */
        private const val PERIOD_MINUTES = 15L

        /** Android stops a run at ten minutes; this leaves room to stop the core. */
        private val SETTLE_BUDGET = 8.minutes

        /**
         * Schedule the periodic sync, keeping the one already scheduled and
         * its timing. Called on every process start, a start Android makes to
         * run this very work included, so it must not touch a scheduled
         * request: replacing one cancels the run being delivered. A changed
         * request therefore takes a new [WORK_NAME].
         */
        fun schedule(context: Context) {
            val constraints = Constraints.Builder()
                .setRequiredNetworkType(NetworkType.CONNECTED)
                .setRequiresBatteryNotLow(true)
                .build()
            val request = PeriodicWorkRequestBuilder<PeriodicSyncWorker>(PERIOD_MINUTES, TimeUnit.MINUTES)
                .setConstraints(constraints)
                .build()
            WorkManager.getInstance(context)
                .enqueueUniquePeriodicWork(WORK_NAME, ExistingPeriodicWorkPolicy.KEEP, request)
        }
    }
}
