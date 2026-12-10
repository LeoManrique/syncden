package app.syncden.ui.devices

import app.syncden.contract.AccountDevice
import app.syncden.contract.ContractCopy
import app.syncden.ui.components.AppIcon
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private val NOW: Instant = Instant.parse("2026-10-01T12:00:00Z")

private fun device(
    id: String,
    hostname: String? = id,
    online: Boolean = true,
    folders: List<String> = emptyList(),
    thisDevice: Boolean = false,
    os: String? = "linux",
    lastSeen: String = "2026-10-01T09:00:00Z",
) = AccountDevice(
    device_id = id,
    hostname = hostname,
    os = os,
    online = online,
    last_seen = lastSeen,
    folder_ids = folders,
    this_device = thisDevice,
)

private fun devices(vararg others: AccountDevice) =
    Devices("phone-id", listOf(device("phone-id", "Pixel", folders = listOf("docs"), thisDevice = true)) + others)

class DevicesTest {
    @Test
    fun the_list_is_unknown_until_it_holds_this_device() {
        assertFalse(Devices().known)
        assertTrue(devices().known)
    }

    @Test
    fun this_device_labels_as_this_device() {
        assertEquals(ContractCopy.devicesThisDevice, devices().label("phone-id"))
    }

    @Test
    fun the_device_count_includes_this_device() {
        assertEquals(2, devices(device("mac-id", folders = listOf("docs"))).deviceCount("docs"))
    }

    @Test
    fun a_folder_no_listed_device_syncs_has_no_device_count() {
        assertNull(devices().deviceCount("music"))
    }

    @Test
    fun an_unread_list_has_no_device_count() {
        assertNull(Devices().deviceCount("docs"))
    }

    @Test
    fun a_listed_device_labels_as_its_hostname() {
        assertEquals("mac", devices(device("mac-id", "mac")).label("mac-id"))
    }

    @Test
    fun an_unlisted_device_labels_as_the_start_of_its_id() {
        assertEquals("abcdefg", devices().label("abcdefghij"))
    }

    @Test
    fun a_device_without_a_hostname_is_named_by_its_id() {
        assertEquals("abcdefg", deviceName(device("abcdefghij", hostname = "")))
    }

    @Test
    fun others_list_online_devices_first_then_by_name() {
        val list = devices(
            device("c", "mac10", folders = listOf("docs")),
            device("a", "mac2", folders = listOf("docs")),
            device("b", "alpha", online = false, folders = listOf("docs")),
        )
        assertEquals(listOf("mac2", "mac10", "alpha"), list.others("docs").map(::deviceName))
    }

    @Test
    fun others_leave_out_this_device_and_devices_without_the_folder() {
        val list = devices(device("mac", folders = listOf("music")))
        assertEquals(emptyList<AccountDevice>(), list.others("docs"))
    }

    @Test
    fun folders_to_join_skip_local_ones_and_sort_by_id() {
        val list = devices(device("mac", folders = listOf("photos", "docs")), device("pc", folders = listOf("music")))
        assertEquals(listOf("music", "photos"), list.remoteOnlyFolders(setOf("docs")).map { it.id })
    }

    @Test
    fun a_folder_to_join_lists_only_the_other_devices_with_it() {
        val list = devices(device("mac", folders = listOf("music")), device("pc", folders = listOf("music")))
        assertEquals(listOf("mac", "pc"), list.remoteOnlyFolders(emptySet()).single().devices.map { it.device_id })
    }

    @Test
    fun a_known_system_reads_in_words() {
        assertEquals(ContractCopy.foldersOsMacos, osName("darwin"))
    }

    @Test
    fun an_iphone_reads_as_ios() {
        assertEquals(ContractCopy.foldersOsIos, osName("ios"))
    }

    @Test
    fun an_iphone_shows_a_phone() {
        assertEquals(AppIcon.Phone, deviceIcon("ios"))
    }

    @Test
    fun an_unknown_system_reads_as_its_token() {
        assertEquals("plan9", osName("plan9"))
    }

    @Test
    fun a_missing_system_reads_as_unknown() {
        assertEquals(ContractCopy.foldersOsUnknown, osName(null))
    }

    @Test
    fun an_offline_device_says_when_it_was_last_seen() {
        assertEquals("Linux · Last seen 3h ago", deviceDetail(device("pc", online = false), NOW))
    }

    @Test
    fun an_online_device_says_only_its_system() {
        assertEquals("Linux", deviceDetail(device("pc"), NOW))
    }

    @Test
    fun a_devices_folders_read_by_name_in_natural_order() {
        val names = mapOf("a" to "Thesis 10", "b" to "thesis 2")
        assertEquals("thesis 2 and Thesis 10", deviceFolders(device("pc", folders = listOf("a", "b")), names::getValue))
    }

    @Test
    fun a_device_with_no_folders_says_so() {
        assertEquals(ContractCopy.devicesNoFolders, deviceFolders(device("pc"), { it }))
    }

    @Test
    fun natural_order_compares_numbers_by_value() {
        assertTrue(NaturalOrder.compare("mac2", "mac10") < 0)
    }

    @Test
    fun natural_order_ignores_case() {
        assertEquals(0, NaturalOrder.compare("Mac", "mac"))
    }
}
