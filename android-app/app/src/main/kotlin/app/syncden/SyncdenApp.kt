package app.syncden

import android.app.Application
import androidx.lifecycle.ProcessLifecycleOwner
import androidx.lifecycle.lifecycleScope
import app.syncden.core.CoreHost
import app.syncden.core.DeviceName
import app.syncden.core.ForegroundSync
import app.syncden.core.PlatformTls
import app.syncden.core.SyncActivityWatch
import app.syncden.core.UniffiCoreRuntime
import app.syncden.sync.PeriodicSyncWorker
import app.syncden.sync.TransferKeeper
import app.syncden.sync.TransferNotification

/**
 * The process: installs the platform TLS trust, owns the shared [CoreHost] and
 * its [SyncActivityWatch], and wires up foreground, transfer and periodic sync.
 * The core's state lives in [filesDir].
 */
class SyncdenApp : Application() {
    lateinit var core: CoreHost
        private set

    lateinit var syncActivity: SyncActivityWatch
        private set

    override fun onCreate() {
        super.onCreate()
        // Before any core start, so every HTTPS client the core builds checks
        // certificates through the platform's trust manager.
        PlatformTls.install()
        core = CoreHost(UniffiCoreRuntime(filesDir, deviceName = { DeviceName.read(contentResolver) }))
        val process = ProcessLifecycleOwner.get()
        syncActivity = SyncActivityWatch(core, process.lifecycleScope)
        TransferNotification.createChannel(this)
        val transfers = TransferKeeper(this, core, syncActivity, process.lifecycleScope)
        process.lifecycle.addObserver(ForegroundSync(core, transfers, process.lifecycleScope))
        PeriodicSyncWorker.schedule(this)
    }
}
