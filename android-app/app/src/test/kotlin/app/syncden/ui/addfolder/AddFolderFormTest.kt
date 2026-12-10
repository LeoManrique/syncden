package app.syncden.ui.addfolder

import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderMode
import app.syncden.ui.FolderRules
import app.syncden.ui.RulesDraft
import app.syncden.ui.RulesEdits
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AddFolderFormTest {
    @Test
    fun an_id_this_device_already_has_is_refused_before_it_is_sent() {
        assertEquals("Couldn't add folder: a folder with this id already exists", addFolderProblem("docs", setOf("docs")))
    }

    @Test
    fun a_new_id_passes() {
        assertNull(addFolderProblem("music", setOf("docs")))
    }

    @Test
    fun an_add_that_syncs_everything_sends_no_include_list() {
        val request = addFolderRequest("docs", "/storage/emulated/0/docs", " Docs ", AddRules.Join(RulesDraft(include = "saves", ignore = "*.log")))
        assertEquals(FolderMode.Except, request.mode)
        assertEquals(emptyList<String>(), request.include)
        assertEquals(listOf("*.log"), request.ignore)
        assertNull(request.replace)
    }

    @Test
    fun a_sync_only_add_sends_every_include_line() {
        val request = addFolderRequest("game", "/storage/emulated/0/game", "", AddRules.Join(RulesDraft(FolderMode.Only, "saves\n\n!saves/old", "")))
        assertEquals(FolderMode.Only, request.mode)
        assertEquals(listOf("saves", "", "!saves/old"), request.include)
    }

    @Test
    fun a_joined_folders_rules_left_as_shown_send_nothing_to_join() {
        val stored = FolderRules(ignore = listOf("*", "!*.sav"))
        val rules = addRules(StoredRules.Known(stored), stored, RulesDraft.of(stored))
        assertEquals(AddRules.AsStored, rules)
        val request = addFolderRequest("nds", "/storage/emulated/0/nds", "", rules)
        assertEquals(FolderMode.Except, request.mode)
        assertEquals(emptyList<String>(), request.ignore)
        assertEquals(emptyList<String>(), request.include)
        assertNull(request.replace)
    }

    @Test
    fun a_joined_folders_edited_rules_replace_them_with_the_include_list_in_either_mode() {
        val stored = FolderRules(FolderMode.Only, listOf("*.sav"), emptyList())
        val edited = RulesDraft(FolderMode.Except, "*.sav", "*.log")
        val rules = addRules(StoredRules.Known(stored), stored, edited)
        assertEquals(AddRules.Replace(edited), rules)
        val request = addFolderRequest("nds", "/storage/emulated/0/nds", "", rules)
        assertEquals(FolderMode.Except, request.mode)
        assertEquals(listOf("*.sav"), request.include)
        assertEquals(listOf("*.log"), request.ignore)
        assertEquals(true, request.replace)
    }

    @Test
    fun a_joined_folder_whose_rules_are_unknown_joins_what_is_typed() {
        val typed = RulesDraft(ignore = "*.tmp")
        assertEquals(AddRules.Join(typed), addRules(StoredRules.Unknown, FolderRules(), typed))
    }

    @Test
    fun lines_typed_before_the_rules_loaded_replace_them_joined() {
        val stored = FolderRules(ignore = listOf("*", "!*.sav"))
        val draft = RulesEdits(ignore = "*.log").joiningTyped(stored).over(stored)
        val request = addFolderRequest("nds", "/storage/emulated/0/nds", "", addRules(StoredRules.Known(stored), stored, draft))
        assertEquals(listOf("*", "!*.sav", "*.log"), request.ignore)
        assertEquals(true, request.replace)
    }

    @Test
    fun a_new_folder_has_no_note_under_its_rules() {
        assertNull(storedNote(null))
    }

    @Test
    fun rules_still_loading_say_so() {
        assertEquals(ContractCopy.addFolderRulesLoading, storedNote(StoredRules.Loading))
    }

    @Test
    fun known_rules_have_no_note() {
        assertNull(storedNote(StoredRules.Known(FolderRules())))
    }

    @Test
    fun unknown_rules_say_typed_lines_join_them() {
        assertEquals(ContractCopy.addFolderRulesUnknown, storedNote(StoredRules.Unknown))
    }

    @Test
    fun the_rules_label_counts_the_skip_list_while_everything_syncs() {
        assertEquals("Ignore files in this folder (2)", rulesLabel(RulesDraft(include = "saves", ignore = "*.log\ntmp")))
    }

    @Test
    fun the_rules_label_counts_the_include_list_in_sync_only_mode() {
        assertEquals("Sync only some files (1)", rulesLabel(RulesDraft(FolderMode.Only, "saves", "*.log\ntmp")))
    }

    @Test
    fun the_rules_label_has_no_count_while_its_list_is_empty() {
        assertEquals(ContractCopy.addFolderOnlyPatterns, rulesLabel(RulesDraft(FolderMode.Only, "", "*.log")))
    }
}
