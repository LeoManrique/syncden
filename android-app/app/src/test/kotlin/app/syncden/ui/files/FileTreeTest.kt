package app.syncden.ui.files

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FileTreeTest {
    @Test
    fun each_folder_is_one_root() {
        val roots = buildFileTree(listOf(tracked("a.txt", "docs"), tracked("b.txt", "music"), tracked("c.txt", "docs")))
        assertEquals(listOf("docs", "music"), names(roots))
        assertEquals(listOf("a.txt", "c.txt"), names(roots[0].children))
    }

    @Test
    fun the_segments_of_a_path_become_folders() {
        val root = buildFileTree(listOf(tracked("thesis/chapters/one.md"))).single()
        val thesis = root.children.single()
        val chapters = thesis.children.single()
        assertTrue(thesis.isFolder)
        assertEquals("thesis/chapters", chapters.path)
        assertEquals("thesis/chapters/one.md", chapters.children.single().file?.relative_path)
    }

    @Test
    fun folders_come_before_files_then_by_name() {
        val root = buildFileTree(listOf(tracked("b.txt"), tracked("z/x.txt"), tracked("a.txt"), tracked("m/y.txt"))).single()
        assertEquals(listOf("m", "z", "a.txt", "b.txt"), names(root.children))
    }

    @Test
    fun an_empty_directory_shows_as_a_folder_carrying_its_row() {
        val node = buildFileTree(listOf(tracked("empty", directory = true))).single().children.single()
        assertTrue(node.isFolder)
        assertTrue(node.children.isEmpty())
        assertEquals("empty", node.file?.relative_path)
    }

    @Test
    fun a_directory_row_and_its_childrens_folder_are_one_node() {
        val root = buildFileTree(listOf(tracked("photos/a.jpg"), tracked("photos", directory = true))).single()
        val photos = root.children.single()
        assertEquals("photos", photos.file?.relative_path)
        assertEquals(listOf("a.jpg"), names(photos.children))
    }

    @Test
    fun a_file_and_a_folder_of_the_same_name_show_as_the_folder() {
        val root = buildFileTree(listOf(tracked("notes"), tracked("notes/today.md"))).single()
        val notes = root.children.single()
        assertTrue(notes.isFolder)
        assertEquals(listOf("today.md"), names(notes.children))
    }

    @Test
    fun a_file_leaf_is_not_a_folder() {
        val leaf = buildFileTree(listOf(tracked("a.txt"))).single().children.single()
        assertFalse(leaf.isFolder)
        assertTrue(leaf.children.isEmpty())
    }

    @Test
    fun a_roots_key_never_matches_a_childs() {
        val root = buildFileTree(listOf(tracked("x"))).single()
        assertEquals("docs:", root.key)
        assertEquals("docs:x", root.children.single().key)
    }

    @Test
    fun every_folder_key_is_in_the_expand_all_set() {
        val roots = buildFileTree(listOf(tracked("a/b/c.txt"), tracked("d.txt")))
        assertEquals(setOf("docs:", "docs:a", "docs:a/b"), allFolderKeys(roots))
    }

    @Test
    fun a_closed_folder_hides_its_children() {
        val roots = buildFileTree(listOf(tracked("a/b.txt"), tracked("c.txt")))
        val rows = visibleRows(roots, expanded = setOf("docs:"))
        assertEquals(listOf("docs", "a", "c.txt"), rows.map { it.node.name })
    }

    @Test
    fun an_open_folder_lists_its_children_one_level_deeper() {
        val roots = buildFileTree(listOf(tracked("a/b.txt")))
        val rows = visibleRows(roots, expanded = setOf("docs:", "docs:a"))
        assertEquals(listOf(0, 1, 2), rows.map { it.level })
    }
}
