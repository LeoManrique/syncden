package app.syncden.ui

import app.syncden.contract.FolderMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FolderRulesTest {
    private val saved = FolderRules(FolderMode.Only, listOf("saves", "!saves/old"), listOf("*.log"))

    @Test
    fun an_unedited_draft_holds_the_saved_rules() {
        assertEquals(saved, RulesDraft.of(saved).rules)
    }

    @Test
    fun blank_lines_alone_leave_a_draft_unchanged() {
        val draft = RulesDraft.of(saved)
        assertEquals(saved, draft.copy(ignore = draft.ignore + "\n\n").rules)
    }

    @Test
    fun switching_the_mode_alone_changes_the_rules() {
        assertNotEquals(saved, RulesDraft.of(saved).copy(mode = FolderMode.Except).rules)
    }

    @Test
    fun switching_the_mode_keeps_both_texts() {
        val draft = RulesDraft.of(saved).copy(mode = FolderMode.Except)
        assertEquals(saved.include, draft.rules.include)
        assertEquals(saved.ignore, draft.rules.ignore)
    }

    @Test
    fun sync_only_with_nothing_to_include_is_not_complete() {
        assertFalse(RulesDraft(FolderMode.Only, "!cache", "").complete)
    }

    @Test
    fun syncing_everything_is_complete_without_an_include_list() {
        assertTrue(RulesDraft(FolderMode.Except, "", "").complete)
    }

    @Test
    fun no_edits_show_the_saved_rules() {
        assertEquals(RulesDraft.of(saved), RulesEdits().over(saved))
    }

    @Test
    fun editing_one_area_records_only_that_part() {
        val shown = RulesEdits().over(saved)
        val edits = RulesEdits().editing(shown, shown.copy(ignore = "*.tmp"))
        assertEquals(RulesEdits(ignore = "*.tmp"), edits)
    }

    @Test
    fun an_untouched_part_follows_a_change_from_elsewhere() {
        val moved = saved.copy(include = listOf("roms"))
        val edits = RulesEdits(ignore = "*.tmp").following(saved, moved)
        assertEquals(moved.include, patternsIn(edits.over(moved).include))
        assertEquals("*.tmp", edits.ignore)
    }

    @Test
    fun an_edit_still_holding_the_old_list_follows_its_move() {
        val moved = saved.copy(ignore = listOf("*.bak"))
        val edits = RulesEdits(ignore = "*.log\n").following(saved, moved)
        assertNull(edits.ignore)
    }

    @Test
    fun a_part_that_did_not_move_keeps_its_text_as_typed() {
        val moved = saved.copy(include = listOf("roms"))
        val edits = RulesEdits(ignore = "*.log\n").following(saved, moved)
        assertEquals("*.log\n", edits.ignore)
    }

    @Test
    fun a_chosen_mode_still_matching_the_old_one_follows_its_move() {
        val moved = saved.copy(mode = FolderMode.Except)
        assertNull(RulesEdits(mode = FolderMode.Only).following(saved, moved).mode)
        assertEquals(FolderMode.Except, RulesEdits(mode = FolderMode.Except).following(saved, saved).mode)
    }

    @Test
    fun saved_edits_naming_an_unknown_mode_restore_without_it() {
        assertEquals(RulesEdits(include = "*.sav"), RulesEdits.Saver.restore(listOf("Sometimes", "*.sav", null)))
    }

    @Test
    fun saved_rules_naming_an_unknown_mode_are_not_restored() {
        assertNull(FolderRules.Saver.restore(listOf("Sometimes", "", "")))
    }

    @Test
    fun saved_rules_restore_their_lists() {
        assertEquals(saved, FolderRules.Saver.restore(listOf("Only", "saves\n!saves/old", "*.log")))
    }

    @Test
    fun typed_lines_join_rules_that_load_after_them() {
        val loaded = FolderRules(ignore = listOf("*", "!*.sav"))
        assertEquals("*\n!*.sav\n*.tmp", RulesEdits(ignore = "*.tmp").joiningTyped(loaded).ignore)
    }

    @Test
    fun typed_lines_over_rules_that_load_empty_stay_as_typed() {
        assertEquals("*.tmp\n", RulesEdits(ignore = "*.tmp\n").joiningTyped(FolderRules()).ignore)
    }

    @Test
    fun blank_typed_lines_leave_rules_that_load_shown() {
        assertNull(RulesEdits(include = "\n").joiningTyped(saved).include)
    }

    @Test
    fun a_typed_mode_stays_when_the_rules_load() {
        assertEquals(FolderMode.Only, RulesEdits(mode = FolderMode.Only).joiningTyped(FolderRules()).mode)
    }
}
