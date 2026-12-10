package app.syncden.ui.files

import app.syncden.contract.FileStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FileIndexTest {
    @Test
    fun the_leaves_leave_out_directories() {
        val index = FileIndex(listOf(tracked("photos", directory = true), tracked("photos/a.jpg")))
        assertEquals(listOf("photos/a.jpg"), index.leaves.map { it.relative_path })
    }

    @Test
    fun a_file_is_found_by_its_folder_and_path() {
        val index = FileIndex(listOf(tracked("a.txt", "docs"), tracked("a.txt", "music", status = FileStatus.Pending)))
        assertEquals(FileStatus.Pending, index.file(FileRef("music", "a.txt"))?.status)
    }

    @Test
    fun a_directory_is_not_found_as_a_file() {
        val index = FileIndex(listOf(tracked("photos", directory = true)))
        assertNull(index.file(FileRef("docs", "photos")))
    }

    @Test
    fun a_filter_counts_one_folders_files() {
        val index = FileIndex(
            listOf(
                tracked("a", "docs", FileStatus.Pending),
                tracked("b", "docs", FileStatus.Uploading),
                tracked("c", "music", FileStatus.Pending),
            ),
        )
        assertEquals(2, index.count(FileFilter.Pending, "docs"))
    }

    @Test
    fun a_filter_counts_every_folder_without_one() {
        val index = FileIndex(listOf(tracked("a", "docs", FileStatus.ErrorUpload), tracked("b", "music", FileStatus.ErrorSave)))
        assertEquals(2, index.count(FileFilter.Errors))
    }

    @Test
    fun all_counts_every_file_but_no_directory() {
        val index = FileIndex(listOf(tracked("d", directory = true), tracked("d/a"), tracked("b", status = FileStatus.Ignored)))
        assertEquals(2, index.count(FileFilter.All))
    }

    @Test
    fun a_folder_with_no_files_counts_zero() {
        assertEquals(0, FileIndex.Empty.count(FileFilter.Pending, "docs"))
    }

    @Test
    fun the_groups_follow_the_folders_order_under_their_names() {
        val index = FileIndex(listOf(tracked("a", "docs"), tracked("b", "music")))
        val groups = index.groups(listOf(folder("music", "Music"), folder("docs")))
        assertEquals(listOf("Music", "docs"), names(groups))
        assertEquals(listOf("b"), names(groups[0].children))
    }

    @Test
    fun a_folder_with_no_rows_gets_an_empty_group() {
        val group = FileIndex.Empty.groups(listOf(folder("docs"))).single()
        assertTrue(group.isFolder)
        assertTrue(group.children.isEmpty())
        assertEquals("docs:", group.key)
    }

    @Test
    fun pending_holds_a_delete_not_yet_announced() {
        assertTrue(FileFilter.Pending.matches(FileStatus.PendingDelete))
    }

    @Test
    fun pending_holds_a_file_moving() {
        assertTrue(FileFilter.Pending.matches(FileStatus.Downloading))
    }

    @Test
    fun pending_leaves_out_synced_files() {
        assertFalse(FileFilter.Pending.matches(FileStatus.Synced))
    }

    @Test
    fun errors_hold_a_failed_download() {
        assertTrue(FileFilter.Errors.matches(FileStatus.ErrorDownload))
    }

    @Test
    fun errors_leave_out_ignored_files() {
        assertFalse(FileFilter.Errors.matches(FileStatus.Ignored))
    }
}
