package app.syncden.core

import app.syncden.contract.SyncState
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

private val QUIET = 3.seconds
private val STALLED_QUIET = 30.seconds

// The virtual clock's controls are experimental.
@OptIn(ExperimentalCoroutinesApi::class)
class SettledForTest {
    @Test
    fun an_idle_core_settles_once_the_window_has_passed() = runTest {
        val state = MutableStateFlow<SyncState?>(SyncState.Idle)
        val settled = async { state.settledFor(QUIET, STALLED_QUIET) }
        advanceTimeBy(QUIET - 1.seconds)
        runCurrent()
        assertFalse("not before the window ends", settled.isCompleted)
        advanceTimeBy(2.seconds)
        runCurrent()
        assertEquals(SyncState.Idle, settled.await())
    }

    @Test
    fun a_busy_answer_inside_the_window_starts_it_again() = runTest {
        val state = MutableStateFlow<SyncState?>(SyncState.Idle)
        val settled = async { state.settledFor(QUIET, STALLED_QUIET) }
        advanceTimeBy(2.seconds)
        state.value = SyncState.Busy
        runCurrent()
        state.value = SyncState.Idle
        runCurrent()
        advanceTimeBy(2.seconds)
        runCurrent()
        assertFalse("the window restarted at the second idle", settled.isCompleted)
        advanceTimeBy(2.seconds)
        runCurrent()
        assertTrue(settled.isCompleted)
    }

    @Test
    fun a_stalled_core_settles_after_its_own_window() = runTest {
        val state = MutableStateFlow<SyncState?>(SyncState.Busy)
        val settled = async { state.settledFor(QUIET, STALLED_QUIET) }
        runCurrent()
        state.value = SyncState.Stalled
        advanceTimeBy(STALLED_QUIET + 1.seconds)
        runCurrent()
        assertEquals(SyncState.Stalled, settled.await())
    }

    @Test
    fun a_stall_shorter_than_its_window_does_not_settle() = runTest {
        val state = MutableStateFlow<SyncState?>(SyncState.Stalled)
        val settled = async { state.settledFor(QUIET, STALLED_QUIET) }
        advanceTimeBy(QUIET + 1.seconds)
        runCurrent()
        assertFalse("a relay blip is not settled", settled.isCompleted)
        state.value = SyncState.Busy
        runCurrent()
        advanceTimeBy(STALLED_QUIET)
        runCurrent()
        assertFalse(settled.isCompleted)
        settled.cancel()
    }

    @Test
    fun no_answer_never_settles() = runTest {
        val state = MutableStateFlow<SyncState?>(null)
        val settled = async { state.settledFor(QUIET, STALLED_QUIET) }
        advanceTimeBy(STALLED_QUIET * 10)
        runCurrent()
        assertFalse(settled.isCompleted)
        settled.cancel()
    }
}
