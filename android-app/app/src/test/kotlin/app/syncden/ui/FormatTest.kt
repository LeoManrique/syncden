package app.syncden.ui

import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

private val NOW: Instant = Instant.parse("2026-09-30T12:00:00Z")

class FormatTest {
    @Test
    fun a_whole_size_drops_its_decimal() {
        assertEquals("1 KB", formatSize(1024))
    }

    @Test
    fun a_fractional_size_keeps_one_decimal() {
        assertEquals("1.5 MB", formatSize(1_572_864))
    }

    @Test
    fun an_empty_size_reads_zero_bytes() {
        assertEquals("0 B", formatSize(0))
    }

    @Test
    fun a_few_seconds_ago_reads_just_now() {
        assertEquals("just now", formatTimeAgo("2026-09-30T11:59:57Z", NOW))
    }

    @Test
    fun minutes_ago_read_in_minutes() {
        assertEquals("5m ago", formatTimeAgo("2026-09-30T11:55:00Z", NOW))
    }

    @Test
    fun a_nanosecond_timestamp_parses() {
        assertEquals("2h ago", formatTimeAgo("2026-09-30T09:59:59.123456789Z", NOW))
    }

    @Test
    fun an_unparseable_timestamp_reads_empty() {
        assertEquals("", formatTimeAgo("yesterday", NOW))
    }

    @Test
    fun a_rename_in_one_directory_shows_basenames() {
        assertEquals("a.txt" to "b.txt", renameSides("notes/a.txt", "notes/b.txt"))
    }

    @Test
    fun a_move_shows_whole_paths() {
        assertEquals("notes/a.txt" to "old/a.txt", renameSides("notes/a.txt", "old/a.txt"))
    }

    @Test
    fun a_time_that_does_not_parse_reads_nothing() {
        assertNull(formatTime("not a time"))
    }

    @Test
    fun a_time_reads_in_the_given_zone() {
        assertNotNull(formatTime("2026-09-30T14:47:00Z", ZoneId.of("UTC")))
    }

    @Test
    fun fill_copy_replaces_every_placeholder() {
        assertEquals("tesis and notes", fillCopy("{first} and {second}", "first" to "tesis", "second" to "notes"))
    }

    @Test
    fun two_names_join_with_and() {
        assertEquals("tesis and notes", joinNames(listOf("tesis", "notes")))
    }

    @Test
    fun three_names_join_with_commas() {
        assertEquals("tesis, notes and music", joinNames(listOf("tesis", "notes", "music")))
    }

    @Test
    fun more_than_three_names_count_the_rest() {
        assertEquals("tesis, notes and 2 more", joinNames(listOf("tesis", "notes", "music", "camera")))
    }

    @Test
    fun one_file_reads_singular() {
        assertEquals("1 file", fileCount(1))
    }

    @Test
    fun several_folders_are_counted() {
        assertEquals("4 folders", folderCount(4))
    }

    @Test
    fun one_day_reads_singular() {
        assertEquals("1 day", pluralize(1, "day"))
    }

    @Test
    fun several_days_read_plural() {
        assertEquals("3 days", pluralize(3, "day"))
    }

    @Test
    fun a_plan_goes_by_its_name() {
        assertEquals("Pro 2 TB", planTitle("Pro 2 TB", "pro"))
    }

    @Test
    fun a_plan_without_a_name_goes_by_its_id_capitalized() {
        assertEquals("Pro", planTitle("", "pro"))
    }
}
