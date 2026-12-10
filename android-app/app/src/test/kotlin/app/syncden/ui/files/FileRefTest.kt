package app.syncden.ui.files

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FileRefTest {
    @Test
    fun a_file_has_no_directory_keys_at_the_top() {
        assertTrue(FileRef("docs", "a.txt").directoryKeys.isEmpty())
    }

    @Test
    fun a_files_directory_keys_run_outermost_first() {
        assertEquals(listOf("docs:a", "docs:a/b"), FileRef("docs", "a/b/c.txt").directoryKeys)
    }

    @Test
    fun a_saved_pick_restores_as_itself() {
        assertEquals(FileRef("docs", "a/b.txt"), FileRef.Saver.restore(listOf("docs", "a/b.txt")))
    }

    @Test
    fun a_saved_empty_pick_restores_as_none() {
        assertNull(FileRef.Saver.restore(emptyList<String>()))
    }
}
