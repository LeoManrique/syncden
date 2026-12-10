package app.syncden.ui

import app.syncden.contract.SyncStats
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

private fun stats(files: Long, size: Long) =
    SyncStats(
        total_files = files,
        total_size = size,
        synced_files = files,
        pending_files = 0,
        error_files = 0,
        sync_skipped_same_hash = 0uL,
        sync_aborted_local_diverged = 0uL,
        sync_conflict_copies_created = 0uL,
    )

class SummaryTotalsTest {
    @Test
    fun totals_wait_for_every_folders_summary() {
        assertNull(summaryTotals(listOf("tesis", "notes"), mapOf("tesis" to stats(3, 100))))
    }

    @Test
    fun totals_add_up_every_folder() {
        val byFolder = mapOf("tesis" to stats(3, 100), "notes" to stats(2, 50))
        assertEquals(SummaryTotals(files = 5, size = 150), summaryTotals(listOf("tesis", "notes"), byFolder))
    }

    @Test
    fun a_summary_of_a_folder_no_longer_listed_is_not_counted() {
        val byFolder = mapOf("tesis" to stats(3, 100), "gone" to stats(9, 900))
        assertEquals(SummaryTotals(files = 3, size = 100), summaryTotals(listOf("tesis"), byFolder))
    }
}
