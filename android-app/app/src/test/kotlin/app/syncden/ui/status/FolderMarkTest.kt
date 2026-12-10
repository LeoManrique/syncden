package app.syncden.ui.status

import app.syncden.contract.ContractCopy
import app.syncden.ui.BadgeKind
import app.syncden.ui.FolderQueue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

private val NO_ROWS = FolderQueue()

class FolderMarkTest {
    @Test
    fun a_watched_folder_with_nothing_queued_is_up_to_date() {
        assertEquals(FolderMark.UpToDate, folderMark(watch("a", "watching"), "connected", NO_ROWS))
    }

    @Test
    fun a_paused_folder_reads_paused_even_with_the_relay_refusing() {
        assertEquals(FolderMark.Paused, folderMark(watch("a", "paused"), "error", NO_ROWS))
    }

    @Test
    fun a_missing_root_reads_missing() {
        assertEquals(FolderMark.Missing, folderMark(watch("a", "error", "root missing"), "connected", NO_ROWS))
    }

    @Test
    fun another_watch_error_reads_unavailable() {
        assertEquals(FolderMark.Unavailable, folderMark(watch("a", "error", "root unreadable"), "connected", NO_ROWS))
    }

    @Test
    fun a_refused_device_stops_every_folder_before_its_retrying_rows() {
        val rows = FolderQueue(retrying = 2, total = 2)
        assertEquals(FolderMark.Stopped, folderMark(watch("a", "watching"), "error", rows))
    }

    @Test
    fun retrying_rows_read_failed_while_offline() {
        val rows = FolderQueue(moving = 1, retrying = 2, total = 3)
        assertEquals(FolderMark.Failed(2), folderMark(watch("a", "watching"), "offline", rows))
    }

    @Test
    fun retrying_rows_win_over_too_large_ones() {
        val rows = FolderQueue(retrying = 1, tooLarge = 2, total = 3)
        assertEquals(FolderMark.Failed(1), folderMark(watch("a", "watching"), "connected", rows))
    }

    @Test
    fun too_large_rows_read_too_large_while_others_move() {
        val rows = FolderQueue(moving = 3, tooLarge = 2, total = 5)
        assertEquals(FolderMark.TooLarge(2), folderMark(watch("a", "watching"), "connected", rows))
    }

    @Test
    fun a_paused_folder_reads_paused_over_its_too_large_rows() {
        val rows = FolderQueue(tooLarge = 1, total = 1)
        assertEquals(FolderMark.Paused, folderMark(watch("a", "paused"), "connected", rows))
    }

    @Test
    fun one_too_large_file_reads_singular() {
        assertEquals(ContractCopy.statusFileTooLarge, FolderMark.TooLarge(1).words)
    }

    @Test
    fun too_large_files_read_as_a_warning() {
        assertEquals(BadgeKind.Warning, FolderMark.TooLarge(1).kind)
    }

    @Test
    fun offline_with_rows_reads_waiting_with_every_row() {
        val rows = FolderQueue(moving = 3, total = 3)
        assertEquals(FolderMark.Waiting(3), folderMark(watch("a", "watching"), "offline", rows))
    }

    @Test
    fun offline_with_nothing_queued_reads_offline() {
        assertEquals(FolderMark.Offline, folderMark(watch("a", "watching"), "offline", NO_ROWS))
    }

    @Test
    fun reaching_the_relay_reads_connecting_and_dims_the_name() {
        val mark = folderMark(watch("a", "watching"), "connecting", NO_ROWS)
        assertEquals(FolderMark.Connecting, mark)
        assertTrue(mark.dimsName)
    }

    @Test
    fun an_unread_relay_reads_disconnected() {
        assertEquals(FolderMark.Disconnected, folderMark(watch("a", "watching"), null, NO_ROWS))
    }

    @Test
    fun moving_rows_read_syncing_while_connected() {
        val rows = FolderQueue(moving = 4, total = 4)
        assertEquals(FolderMark.Syncing(4), folderMark(watch("a", "watching"), "connected", rows))
    }

    @Test
    fun a_scanned_folder_reads_limited_once_nothing_moves() {
        assertEquals(FolderMark.Limited("degraded"), folderMark(watch("a", "degraded"), "connected", NO_ROWS))
    }

    @Test
    fun a_folder_with_no_watch_status_yet_is_judged_by_the_rest() {
        assertEquals(FolderMark.UpToDate, folderMark(null, "connected", NO_ROWS))
    }

    @Test
    fun one_syncing_file_reads_singular() {
        assertEquals(ContractCopy.statusSyncingFile, FolderMark.Syncing(1).words)
    }

    @Test
    fun several_failed_files_are_counted() {
        assertEquals("3 files couldn't sync", FolderMark.Failed(3).words)
    }

    @Test
    fun a_healthy_state_keeps_its_words_muted() {
        assertEquals(BadgeKind.Neutral, FolderMark.UpToDate.wordsKind)
    }

    @Test
    fun a_state_that_wants_a_look_reads_in_its_mark_colour() {
        assertEquals(FolderMark.Paused.kind, FolderMark.Paused.wordsKind)
    }
}
