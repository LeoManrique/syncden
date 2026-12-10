package app.syncden.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PatternTextTest {
    @Test
    fun a_save_sends_every_line_blank_ones_included() {
        assertEquals(listOf("*", "", "!*.sav"), patternLines("*\n\n!*.sav"))
    }

    @Test
    fun a_pasted_windows_line_break_splits_like_any_other() {
        assertEquals(listOf("*", "!*.sav"), patternLines("*\r\n!*.sav"))
    }

    @Test
    fun the_area_counts_only_the_lines_that_carry_a_pattern() {
        assertEquals(listOf("*", "!*.sav"), patternsIn("*\n  \n!*.sav\n"))
    }

    @Test
    fun repeated_lines_keep_their_places() {
        assertEquals(listOf("*.log", "!keep.log", "*.log"), patternsIn("*.log\n!keep.log\n*.log"))
    }

    @Test
    fun a_saved_list_reads_back_as_the_same_lines() {
        val saved = listOf("build/", "!build/keep")
        assertEquals(saved, patternsIn(joinedPatterns(saved)))
    }

    @Test
    fun an_empty_area_holds_no_pattern() {
        assertEquals(emptyList<String>(), patternsIn(""))
    }

    @Test
    fun an_include_line_names_something_to_sync() {
        assertTrue(namesSomething("saves"))
    }

    @Test
    fun an_include_area_of_exceptions_alone_names_nothing() {
        assertFalse(namesSomething("!*.tmp\n!cache"))
    }

    @Test
    fun an_exception_after_an_include_line_still_names_something() {
        assertTrue(namesSomething("saves\n!saves/old"))
    }

    @Test
    fun an_include_area_of_blank_lines_names_nothing() {
        assertFalse(namesSomething("\n   \n"))
    }

    @Test
    fun an_indented_exception_still_names_nothing() {
        assertFalse(namesSomething("  !cache"))
    }
}
