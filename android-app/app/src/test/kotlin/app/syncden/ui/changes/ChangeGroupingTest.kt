package app.syncden.ui.changes

import app.syncden.contract.ContractCopy
import app.syncden.contract.FileEventInfo
import app.syncden.contract.FileEventType
import java.time.Instant
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

private val NOW: Instant = Instant.parse("2026-10-01T12:00:00Z")

private fun change(
    id: String,
    path: String = "$id.txt",
    at: String = "2026-10-01T11:00:00Z",
    type: FileEventType = FileEventType.Modified,
    folder: String = "docs",
    from: String? = null,
    directory: Boolean = false,
    oldPath: String? = null,
) = FileEventInfo(
    event_id = id,
    relative_path = path,
    old_path = oldPath,
    sync_folder = folder,
    event_type = type,
    file_size = 1,
    is_directory = directory,
    from_device = from,
    created_at = at,
)

private fun groups(vararg events: FileEventInfo): List<ChangeGroup> = groupChanges(events.toList(), "phone", NOW)

private fun single(event: FileEventInfo): ChangeGroup = groups(event).single()

/** Checks a group's sentence: its [subject] and the [extra] under it. */
private fun assertSentence(group: ChangeGroup, subject: String, extra: String?) {
    assertEquals(subject, group.subject)
    assertEquals(extra, group.extra)
}

class ChangeGroupingTest {
    @Test
    fun changes_of_one_kind_folder_and_device_within_the_window_group() {
        val result = groups(change("b", at = "2026-10-01T11:04:00Z"), change("a", at = "2026-10-01T11:00:00Z"))
        assertEquals(1, result.size)
        assertEquals(2, result[0].events.size)
    }

    @Test
    fun a_change_past_the_window_starts_a_new_group() {
        val result = groups(change("b", at = "2026-10-01T11:06:00Z"), change("a", at = "2026-10-01T11:00:00Z"))
        assertEquals(2, result.size)
    }

    @Test
    fun another_kind_starts_a_new_group() {
        val result = groups(change("b", type = FileEventType.Created), change("a"))
        assertEquals(2, result.size)
    }

    @Test
    fun another_device_starts_a_new_group() {
        val result = groups(change("b", from = "laptop"), change("a"))
        assertEquals(listOf("laptop", null), result.map { it.origin })
    }

    @Test
    fun this_devices_stamped_id_counts_as_its_own() {
        assertNull(single(change("a", from = "phone")).origin)
    }

    @Test
    fun a_group_keeps_its_oldest_changes_id() {
        val result = groups(change("b"), change("a"))
        assertEquals("a", result[0].id)
    }

    @Test
    fun a_new_directory_hides_what_is_inside_it() {
        val group = groups(
            change("file", path = "drafts/a.md", type = FileEventType.Created),
            change("dir", path = "drafts", type = FileEventType.Created, directory = true),
        ).single()
        assertEquals(listOf("dir"), group.visible.map { it.event_id })
        assertEquals(ContractCopy.activityInsideOne, group.extra)
    }

    @Test
    fun one_file_reads_as_its_name_and_directory() {
        val group = single(change("a", path = "notes/2026/plan.md"))
        assertEquals("plan.md", group.subject)
        assertEquals("notes/2026", group.directory)
        assertNull(group.extra)
    }

    @Test
    fun a_directory_reads_as_a_named_folder() {
        assertEquals("folder drafts", single(change("a", path = "drafts", directory = true)).subject)
    }

    @Test
    fun a_rename_in_one_directory_reads_as_two_names() {
        val group = single(change("a", path = "notes/new.md", oldPath = "notes/old.md", type = FileEventType.Renamed))
        assertEquals("old.md → new.md", group.subject)
    }

    @Test
    fun a_move_reads_as_two_paths() {
        val group = single(change("a", path = "b/x.md", oldPath = "a/x.md", type = FileEventType.Renamed))
        assertEquals("a/x.md → b/x.md", group.subject)
    }

    @Test
    fun two_files_are_counted_and_named() {
        val group = groups(change("b", path = "z.md"), change("a", path = "a.md")).single()
        assertEquals("2 files", group.subject)
        assertEquals("a.md, z.md", group.extra)
    }

    @Test
    fun one_path_changed_several_times_reads_as_that_path_and_how_many_times() {
        val group = groups(
            change("c", path = "saves/userdata.dat", at = "2026-10-01T11:06:00Z"),
            change("b", path = "saves/userdata.dat", at = "2026-10-01T11:03:00Z"),
            change("a", path = "saves/userdata.dat", at = "2026-10-01T11:00:00Z"),
        ).single()
        assertEquals(3, group.events.size)
        assertSentence(group, subject = "userdata.dat", extra = "3 times")
        assertEquals("saves", group.directory)
    }

    @Test
    fun two_paths_with_repeats_count_and_name_each_path_once() {
        val group = groups(change("c", path = "b.dat"), change("b", path = "a.dat"), change("a", path = "b.dat")).single()
        assertEquals(3, group.events.size)
        assertSentence(group, subject = "2 files", extra = "a.dat, b.dat")
    }

    @Test
    fun more_than_three_files_name_three_and_trail_off() {
        val group = groups(change("d"), change("c"), change("b"), change("a")).single()
        assertEquals("4 files", group.subject)
        assertEquals("b.txt, c.txt, d.txt, …", group.extra)
    }

    @Test
    fun files_and_directories_together_read_as_items() {
        val group = groups(change("b", path = "x.md"), change("a", path = "dir", directory = true)).single()
        assertEquals("2 items", group.subject)
    }

    @Test
    fun groups_fall_under_today_yesterday_and_their_date() {
        val result = groupDays(
            groups(
                change("c", at = "2026-10-01T09:00:00Z"),
                change("b", at = "2026-09-30T09:00:00Z"),
                change("a", at = "2026-09-28T09:00:00Z"),
            ),
            NOW,
            ZoneOffset.UTC,
        )
        assertEquals(ContractCopy.activityToday, result[0].title)
        assertEquals(ContractCopy.activityYesterday, result[1].title)
        assertEquals(3, result.size)
    }

    @Test
    fun an_unreadable_time_sorts_as_now() {
        val result = groupDays(groups(change("a", at = "not a time")), NOW, ZoneOffset.UTC)
        assertEquals(ContractCopy.activityToday, result.single().title)
    }

    @Test
    fun the_location_names_the_folder_the_device_and_the_names() {
        val group = groups(change("b", from = "laptop"), change("a", from = "laptop")).single()
        assertEquals("Thesis · MacBook · a.txt, b.txt", groupLocation(group, folderName = "Thesis", deviceName = "MacBook"))
    }

    @Test
    fun the_location_shows_the_directory_where_no_folder_is_named() {
        val group = single(change("a", path = "notes/plan.md"))
        assertEquals("notes", groupLocation(group, folderName = null, deviceName = null))
    }

    @Test
    fun a_renames_full_line_shows_both_paths() {
        assertEquals("a/x.md → b/x.md", pathText(change("a", path = "b/x.md", oldPath = "a/x.md", type = FileEventType.Renamed)))
    }
}
