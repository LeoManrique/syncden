package app.syncden.ui

import app.syncden.contract.AccountDevice
import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderMode
import app.syncden.ui.devices.Devices
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

private fun device(id: String, folders: List<String>, thisDevice: Boolean = false) =
    AccountDevice(
        device_id = id,
        hostname = id,
        online = true,
        last_seen = "2026-10-01T09:00:00Z",
        folder_ids = folders,
        this_device = thisDevice,
    )

private fun devicesWith(vararg others: AccountDevice) =
    Devices("phone", listOf(device("phone", listOf("docs"), thisDevice = true)) + others)

class FolderOptionsCopyTest {
    @Test
    fun removing_a_folder_before_the_devices_are_read_says_the_relay_decides() {
        assertEquals(ContractCopy.folderPageRemoveNoteUnknown, removeNote(Devices(), "docs"))
    }

    @Test
    fun removing_a_folder_no_one_else_has_says_its_relay_copy_goes() {
        assertEquals(ContractCopy.folderPageRemoveNoteLast, removeNote(devicesWith(), "docs"))
    }

    @Test
    fun removing_a_folder_one_other_device_has_says_so() {
        assertEquals(ContractCopy.folderPageRemoveNoteOne, removeNote(devicesWith(device("mac", listOf("docs"))), "docs"))
    }

    @Test
    fun removing_a_folder_several_devices_have_counts_them() {
        val devices = devicesWith(device("mac", listOf("docs")), device("pc", listOf("docs")), device("tab", listOf("docs")))
        assertEquals(fillCopy(ContractCopy.folderPageRemoveNoteMany, "count" to 3), removeNote(devices, "docs"))
    }

    @Test
    fun synced_with_says_nothing_until_the_devices_are_read() {
        assertNull(syncedWithNote(Devices(), "docs"))
    }

    @Test
    fun synced_with_says_only_this_device_when_no_other_has_it() {
        assertEquals(ContractCopy.folderPageDevicesOnlyThis, syncedWithNote(devicesWith(), "docs"))
    }

    @Test
    fun synced_with_counts_this_device_too() {
        val devices = devicesWith(device("mac", listOf("docs")), device("pc", listOf("docs")))
        assertEquals("3 devices", syncedWithNote(devices, "docs"))
    }

    @Test
    fun the_global_patterns_note_says_when_there_are_none() {
        assertEquals(ContractCopy.folderPageGlobalPatternsNone, globalPatternsNote(0))
    }

    @Test
    fun the_global_patterns_note_counts_one() {
        assertEquals(ContractCopy.folderPageGlobalPatternsOne, globalPatternsNote(1))
    }

    @Test
    fun the_global_patterns_note_counts_several() {
        assertEquals("Plus 4 patterns for all folders.", globalPatternsNote(4))
    }

    @Test
    fun the_rules_row_counts_the_skip_list_while_everything_else_syncs() {
        assertEquals(PhoneCopy.ignorePatternsRow(2), folderRulesRow(FolderRules(include = listOf("saves"), ignore = listOf("*.log", "tmp"))))
    }

    @Test
    fun the_rules_row_names_the_include_list_in_sync_only_mode() {
        val rules = FolderRules(mode = FolderMode.Only, include = listOf("*.sav", "saves"), ignore = listOf("*.log"))
        assertEquals("Only *.sav, saves", folderRulesRow(rules))
    }
}
