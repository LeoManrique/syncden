package app.syncden.ui

import org.junit.Assert.assertEquals
import org.junit.Test

private val RESUME_FAILED = PauseFailure(pausing = false, message = "Couldn't resume folder: busy")
private val PAUSE_FAILED = PauseFailure(pausing = true, message = "Couldn't pause folder: busy")

class PauseFailuresTest {
    @Test
    fun a_failed_resume_stays_while_the_folder_is_paused() {
        val errors = mapOf("tesis" to RESUME_FAILED)
        assertEquals(errors, failuresStillOpen(errors, listOf("tesis"), paused = setOf("tesis")))
    }

    @Test
    fun a_failed_resume_clears_once_the_folder_runs() {
        val errors = mapOf("tesis" to RESUME_FAILED)
        assertEquals(emptyMap<String, PauseFailure>(), failuresStillOpen(errors, listOf("tesis"), paused = emptySet()))
    }

    @Test
    fun a_failed_pause_clears_once_the_folder_is_paused() {
        val errors = mapOf("tesis" to PAUSE_FAILED)
        assertEquals(emptyMap<String, PauseFailure>(), failuresStillOpen(errors, listOf("tesis"), paused = setOf("tesis")))
    }

    @Test
    fun a_removed_folders_failure_clears() {
        val errors = mapOf("tesis" to RESUME_FAILED)
        assertEquals(emptyMap<String, PauseFailure>(), failuresStillOpen(errors, listOf("notes"), paused = setOf("tesis")))
    }
}
