package app.syncden.ui.files

import app.syncden.contract.FailReason
import app.syncden.contract.FileStatus
import org.junit.Assert.assertEquals
import org.junit.Test

class FileCopyTest {
    @Test
    fun a_parked_too_large_upload_reads_too_large() {
        assertEquals("Too large", fileBadge(FileStatus.ErrorUpload, FailReason.FileTooLarge).label)
    }

    @Test
    fun another_failed_upload_reads_its_status() {
        assertEquals("Error", fileBadge(FileStatus.ErrorUpload, FailReason.Unreadable).label)
    }

    @Test
    fun the_delete_question_without_a_count_asks_about_every_device() {
        assertEquals("Delete \"a.txt\" on every device that syncs this folder?", deleteQuestion("a.txt", devices = null))
    }

    @Test
    fun the_delete_question_for_this_device_alone_names_it() {
        assertEquals("Delete \"a.txt\" on this device?", deleteQuestion("a.txt", devices = 1))
    }

    @Test
    fun the_delete_question_counts_the_devices() {
        assertEquals("Delete \"a.txt\" on all 3 devices?", deleteQuestion("a.txt", devices = 3))
    }
}
