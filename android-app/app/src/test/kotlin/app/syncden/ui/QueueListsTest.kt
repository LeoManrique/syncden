package app.syncden.ui

import app.syncden.contract.ContractCopy
import app.syncden.contract.EventKind
import app.syncden.contract.FailReason
import app.syncden.contract.FileEventType
import app.syncden.contract.FileStatus
import app.syncden.contract.PendingDownload
import app.syncden.contract.PendingUpload
import org.junit.Assert.assertEquals
import org.junit.Test

private fun upload(identity: String, status: FileStatus = FileStatus.Pending, reason: FailReason? = null) =
    PendingUpload(
        folder_id = "docs",
        file_path = "$identity.txt",
        event_type = FileEventType.Created,
        file_identity_id = identity,
        file_size = 10,
        status = status,
        fail_reason = reason,
        updated_at = "2026-09-30T00:00:00Z",
    )

/** An upload parked over the plan's per-file limit. */
private fun tooLarge(identity: String) = upload(identity, FileStatus.ErrorUpload, FailReason.FileTooLarge)

private fun download(identity: String, status: FileStatus = FileStatus.Downloading) =
    PendingDownload(
        folder_id = "docs",
        file_path = "$identity.txt",
        file_identity_id = identity,
        status = status,
        updated_at = "2026-09-30T00:00:00Z",
    )

/** Upload identities in list order. */
private fun QueueLists.uploadIds(): List<String> = uploads.rows.map { it.file_identity_id }

private fun seatedUploads(head: ULong, vararg rows: PendingUpload) =
    QueueLists(uploads = OrderedRows<PendingUpload>().seated(rows.toList(), head) { it.queueKey })

class QueueListsTest {
    @Test
    fun an_event_the_snapshot_already_holds_changes_nothing() {
        val lists = seatedUploads(10uL, upload("a"))
        val next = lists.withUploadEvent(EventKind.UploadCompleted, 10uL, upload("a"))
        assertEquals(listOf("a"), next.uploadIds())
    }

    @Test
    fun an_event_newer_than_the_snapshot_applies() {
        val lists = seatedUploads(10uL, upload("a"))
        val next = lists.withUploadEvent(EventKind.UploadCompleted, 11uL, upload("a"))
        assertEquals(emptyList<String>(), next.uploadIds())
    }

    @Test
    fun an_event_without_an_id_always_applies() {
        val lists = seatedUploads(10uL)
        val next = lists.withUploadEvent(EventKind.UploadQueued, null, upload("a"))
        assertEquals(listOf("a"), next.uploadIds())
    }

    @Test
    fun a_new_row_is_appended_after_the_older_ones() {
        val lists = seatedUploads(1uL, upload("a"), upload("b"))
        val next = lists.withUploadEvent(EventKind.UploadQueued, 2uL, upload("c"))
        assertEquals(listOf("a", "b", "c"), next.uploadIds())
    }

    @Test
    fun a_listed_row_is_replaced_in_place() {
        val lists = seatedUploads(1uL, upload("a"), upload("b"))
        val next = lists.withUploadEvent(EventKind.UploadStarted, 2uL, upload("a", FileStatus.Uploading))
        assertEquals(listOf("a", "b"), next.uploadIds())
        assertEquals(FileStatus.Uploading, next.uploads.rows.first().status)
    }

    @Test
    fun a_snapshot_seats_a_lower_head_after_a_restart() {
        val lists = seatedUploads(500uL, upload("a"))
        val restarted = lists.copy(uploads = lists.uploads.seated(emptyList(), 3uL) { it.queueKey })
        val next = restarted.withUploadEvent(EventKind.UploadQueued, 4uL, upload("b"))
        assertEquals(listOf("b"), next.uploadIds())
    }

    @Test
    fun a_download_event_is_ordered_against_the_download_head_only() {
        val lists = QueueLists(
            uploads = OrderedRows<PendingUpload>().seated(emptyList(), 100uL) { it.queueKey },
            downloads = OrderedRows<PendingDownload>().seated(emptyList(), 5uL) { it.queueKey },
        )
        val next = lists.withDownloadEvent(EventKind.DownloadStarted, 6uL, download("a"))
        assertEquals(1, next.downloads.rows.size)
    }

    @Test
    fun a_completed_download_leaves_the_list() {
        val lists = QueueLists(downloads = OrderedRows<PendingDownload>().seated(listOf(download("a")), 1uL) { it.queueKey })
        val next = lists.withDownloadEvent(EventKind.DownloadCompleted, 2uL, download("a", FileStatus.Synced))
        assertEquals(0, next.downloads.rows.size)
    }

    @Test
    fun a_snapshot_lists_a_shared_identity_once_keeping_the_first_row() {
        val lists = seatedUploads(1uL, upload("a", FileStatus.Uploading), upload("a", FileStatus.Pending))
        assertEquals(listOf("a"), lists.uploadIds())
        assertEquals(FileStatus.Uploading, lists.uploads.rows.first().status)
    }

    @Test
    fun counts_follow_the_pill_of_each_row() {
        val lists = QueueLists(
            uploads = OrderedRows<PendingUpload>().seated(
                listOf(
                    upload("a", FileStatus.Uploading),
                    upload("b", FileStatus.Pending),
                    upload("c", FileStatus.PendingDelete),
                    upload("d", FileStatus.ErrorUpload),
                ),
                1uL,
            ) { it.queueKey },
            downloads = OrderedRows<PendingDownload>().seated(
                listOf(download("e"), download("f", FileStatus.ErrorDownload)),
                1uL,
            ) { it.queueKey },
        )
        assertEquals(QueueCounts(uploading = 1, pending = 2, downloading = 1, retrying = 2), lists.counts)
        assertEquals(6, lists.total)
    }

    @Test
    fun the_summary_reads_all_synced_with_nothing_listed() {
        assertEquals("All files synced", queueSummary(QueueCounts()))
    }

    @Test
    fun the_summary_leaves_out_empty_groups() {
        assertEquals("2 uploading · 1 retrying", queueSummary(QueueCounts(uploading = 2, retrying = 1)))
    }

    @Test
    fun each_folder_counts_its_rows_in_both_directions() {
        val lists = QueueLists(
            uploads = OrderedRows<PendingUpload>().seated(
                listOf(upload("a", FileStatus.Uploading), upload("b", FileStatus.ErrorUpload)),
                1uL,
            ) { it.queueKey },
            downloads = OrderedRows<PendingDownload>().seated(listOf(download("c")), 1uL) { it.queueKey },
        )
        assertEquals(FolderQueue(moving = 2, retrying = 1, total = 3), lists.rows("docs"))
    }

    @Test
    fun a_folder_with_no_rows_reads_empty() {
        assertEquals(FolderQueue(), QueueLists().rows("docs"))
    }

    @Test
    fun a_too_large_row_counts_apart_from_retrying() {
        val lists = seatedUploads(1uL, upload("a", FileStatus.ErrorUpload), tooLarge("b"))
        assertEquals(QueueCounts(retrying = 1, tooLarge = 1), lists.counts)
    }

    @Test
    fun a_too_large_row_is_not_moving() {
        val lists = seatedUploads(1uL, upload("a", FileStatus.Uploading), tooLarge("b"))
        assertEquals(1, lists.counts.moving)
    }

    @Test
    fun a_folder_counts_its_too_large_rows_apart() {
        val lists = seatedUploads(1uL, upload("a"), upload("b", FileStatus.ErrorUpload), tooLarge("c"))
        assertEquals(FolderQueue(moving = 1, retrying = 1, tooLarge = 1, total = 3), lists.rows("docs"))
    }

    @Test
    fun a_storage_full_row_is_still_retrying() {
        val lists = seatedUploads(1uL, upload("a", FileStatus.ErrorUpload, FailReason.StorageFull))
        assertEquals(QueueGroup.Retrying, lists.entries.single().group)
    }

    @Test
    fun the_summary_says_too_large_after_retrying() {
        assertEquals("1 retrying · 2 too large", queueSummary(QueueCounts(retrying = 1, tooLarge = 2)))
    }

    @Test
    fun the_reason_label_uses_the_limit_when_known() {
        assertEquals("Over the 50 MB limit for your plan", failReasonLabel(FailReason.FileTooLarge, 50L * 1024 * 1024))
    }

    @Test
    fun the_reason_label_falls_back_while_the_limit_is_unknown() {
        assertEquals(ContractCopy.failReasonFileTooLarge, failReasonLabel(FailReason.FileTooLarge, null))
    }

    @Test
    fun the_reason_label_reads_no_limit_as_unknown() {
        assertEquals(ContractCopy.failReasonFileTooLarge, failReasonLabel(FailReason.FileTooLarge, 0))
    }

    @Test
    fun another_reason_takes_its_own_label() {
        assertEquals(ContractCopy.failReasonStorageFull, failReasonLabel(FailReason.StorageFull, 50L * 1024 * 1024))
    }

    @Test
    fun entries_list_the_uploads_before_the_downloads() {
        val lists = QueueLists(
            uploads = OrderedRows<PendingUpload>().seated(listOf(upload("a")), 1uL) { it.queueKey },
            downloads = OrderedRows<PendingDownload>().seated(listOf(download("a")), 1uL) { it.queueKey },
        )
        assertEquals(listOf("up:docs:a", "down:docs:a"), lists.entries.map { it.id })
    }

    @Test
    fun a_download_entry_has_no_size_until_it_lands() {
        val lists = QueueLists(downloads = OrderedRows<PendingDownload>().seated(listOf(download("a")), 1uL) { it.queueKey })
        assertEquals(null, lists.entries.single().size)
    }
}
