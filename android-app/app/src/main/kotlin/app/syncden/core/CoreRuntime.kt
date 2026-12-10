package app.syncden.core

import java.io.File

/**
 * The core's run of this process, as [CoreHost] drives it: the app's is
 * [UniffiCoreRuntime], and the host's tests supply their own. Every call but
 * [isRunning] blocks, so the host makes them on the IO dispatcher.
 */
interface CoreRuntime {
    /** Whether a run is active. */
    fun isRunning(): Boolean

    /**
     * Boot a run that sends its events to [events], and return once calls
     * can be made.
     *
     * @throws CoreException.StartFailed with the whole cause chain.
     */
    fun start(events: EventSink)

    /**
     * End the run: calls in flight answer first, then the run winds down.
     * Stopping is crash-safe, so a process killed halfway loses nothing.
     */
    fun stop()
}

/**
 * The core itself, through its UniFFI bindings. Its state lives in
 * [configDir], the app's private files directory, and [deviceName] is read on
 * every start, so the core registers under the phone's current name. The
 * core arms an inotify watcher on each folder as an accelerator between the
 * walks the app asks for.
 */
class UniffiCoreRuntime(private val configDir: File, private val deviceName: () -> String) : CoreRuntime {
    override fun isRunning(): Boolean = app.syncden.core.isRunning()

    override fun start(events: EventSink) {
        val config =
            CoreConfig(
                configDir = configDir.absolutePath,
                deviceName = deviceName(),
                watchMode = WatchMode.ON_DEMAND,
            )
        app.syncden.core.start(config, events)
    }

    override fun stop() {
        app.syncden.core.stop()
    }
}
