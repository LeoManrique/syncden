package app.syncden.core

import app.syncden.storage.AllFilesAccessMissingException
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/** A run that only counts what the host asked of it. */
private class FakeRuntime : CoreRuntime {
    var running = false
    var starts = 0
    var stops = 0

    /** The next start fails the way the core's does. */
    var failNextStart = false

    /** Runs inside every start, while the core boots. */
    var whileBooting: () -> Unit = {}

    override fun isRunning(): Boolean = running

    override fun start(events: EventSink) {
        whileBooting()
        if (failNextStart) {
            failNextStart = false
            throw CoreException.StartFailed("the boot failed")
        }
        starts++
        running = true
    }

    override fun stop() {
        stops++
        running = false
    }
}

class CoreHostTest {
    private val runtime = FakeRuntime()
    private val host = CoreHost(runtime, allFilesAccess = { true })

    @Test
    fun the_first_holder_boots_the_core() = runTest {
        assertTrue(host.hold(CoreHost.Holder.Screens))
        assertEquals(1, runtime.starts)
        assertTrue(host.running.value)
    }

    @Test
    fun a_second_holder_finds_the_core_running() = runTest {
        host.hold(CoreHost.Holder.Screens)
        assertFalse(host.hold(CoreHost.Holder.Worker))
        assertEquals(1, runtime.starts)
    }

    @Test
    fun the_core_stops_only_when_its_last_holder_lets_go() = runTest {
        host.hold(CoreHost.Holder.Screens)
        host.hold(CoreHost.Holder.Transfers)
        host.release(CoreHost.Holder.Screens)
        assertEquals(0, runtime.stops)
        assertTrue(host.running.value)
        host.release(CoreHost.Holder.Transfers)
        assertEquals(1, runtime.stops)
        assertFalse(host.running.value)
    }

    @Test
    fun holding_twice_is_one_hold() = runTest {
        host.hold(CoreHost.Holder.Screens)
        host.hold(CoreHost.Holder.Screens)
        host.release(CoreHost.Holder.Screens)
        assertEquals(1, runtime.stops)
    }

    @Test
    fun each_transfer_hold_is_let_go_of_on_its_own() = runTest {
        host.hold(CoreHost.Holder.Transfers)
        host.hold(CoreHost.Holder.Transfers)
        host.release(CoreHost.Holder.Transfers)
        assertEquals("one transfer hold is left", 0, runtime.stops)
        host.release(CoreHost.Holder.Transfers)
        assertEquals(1, runtime.stops)
    }

    @Test
    fun a_holder_cancelled_while_the_core_boots_still_holds_it() = runTest {
        lateinit var holding: Job
        runtime.whileBooting = { holding.cancel() }
        holding = launch { host.hold(CoreHost.Holder.Worker) }
        holding.join()
        assertTrue(holding.isCancelled)
        assertTrue("the booted core is published", host.running.value)
        host.release(CoreHost.Holder.Worker)
        assertEquals("the cancelled holder's release stops it", 1, runtime.stops)
    }

    @Test
    fun a_holder_that_holds_nothing_stops_nothing() = runTest {
        host.hold(CoreHost.Holder.Screens)
        host.release(CoreHost.Holder.Worker)
        assertEquals(0, runtime.stops)
        assertTrue(host.running.value)
    }

    @Test
    fun a_holder_whose_start_failed_holds_nothing() = runTest {
        runtime.failNextStart = true
        try {
            host.hold(CoreHost.Holder.Worker)
            fail("the start failure reaches the holder")
        } catch (e: CoreException.StartFailed) {
            // Expected.
        }
        assertFalse(host.running.value)
        host.hold(CoreHost.Holder.Screens)
        host.release(CoreHost.Holder.Worker)
        assertEquals("the failed holder's release stops nothing", 0, runtime.stops)
    }

    @Test
    fun a_released_core_boots_again_for_the_next_holder() = runTest {
        host.hold(CoreHost.Holder.Screens)
        host.release(CoreHost.Holder.Screens)
        assertTrue(host.hold(CoreHost.Holder.Worker))
        assertEquals(2, runtime.starts)
    }

    @Test
    fun without_all_files_access_nothing_starts() = runTest {
        val refused = CoreHost(runtime, allFilesAccess = { false })
        try {
            refused.hold(CoreHost.Holder.Worker)
            fail("the missing grant reaches the holder")
        } catch (e: AllFilesAccessMissingException) {
            // Expected.
        }
        assertEquals(0, runtime.starts)
    }
}
