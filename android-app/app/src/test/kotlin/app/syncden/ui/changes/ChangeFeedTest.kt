package app.syncden.ui.changes

import app.syncden.contract.ContractPolicy
import app.syncden.contract.FileEventInfo
import app.syncden.contract.FileEventType
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

private fun event(id: String, folder: String = "docs", at: String = "2026-09-30T00:00:00Z") =
    FileEventInfo(
        event_id = id,
        relative_path = "$id.txt",
        sync_folder = folder,
        event_type = FileEventType.Modified,
        file_size = 1,
        is_directory = false,
        created_at = at,
    )

private fun ChangeFeed.ids(): List<String> = events.map { it.event_id }

class ChangeFeedTest {
    @Test
    fun a_live_event_goes_on_top() {
        val feed = ChangeFeed().read(listOf(event("b"), event("a"))).arrived(event("c"))
        assertEquals(listOf("c", "b", "a"), feed.ids())
    }

    @Test
    fun a_live_event_already_read_from_the_ring_is_listed_once() {
        val feed = ChangeFeed().read(listOf(event("a"))).arrived(event("a"))
        assertEquals(listOf("a"), feed.ids())
    }

    @Test
    fun the_feed_keeps_only_the_ring_cap() {
        val cap = ContractPolicy.activityRingCap.toInt()
        val full = ChangeFeed().read((1..cap).map { event("old$it") })
        val feed = full.arrived(event("new"))
        assertEquals(cap, feed.events.size)
        assertEquals("new", feed.events.first().event_id)
    }

    @Test
    fun a_folders_feed_skips_another_folders_live_change() {
        val feed = ChangeFeed(folder = "docs").read(listOf(event("a"))).arrived(event("b", folder = "music"))
        assertEquals(listOf("a"), feed.ids())
    }

    @Test
    fun a_paused_feed_counts_live_events_without_listing_them() {
        val feed = ChangeFeed().read(listOf(event("a"))).pausedFeed().arrived(event("b")).counted()
        assertEquals(listOf("a"), feed.ids())
        assertEquals(2, feed.newWhilePaused)
    }

    @Test
    fun a_paused_folders_feed_does_not_count_another_folders_change() {
        val feed = ChangeFeed(folder = "docs").pausedFeed().arrived(event("b", folder = "music"))
        assertEquals(0, feed.newWhilePaused)
    }

    @Test
    fun resuming_clears_the_count() {
        val feed = ChangeFeed().pausedFeed().arrived(event("a")).resumed()
        assertFalse(feed.paused)
        assertEquals(0, feed.newWhilePaused)
    }

    @Test
    fun clearing_keeps_a_pause_on_and_counts_as_read() {
        val feed = ChangeFeed().pausedFeed().arrived(event("a")).cleared()
        assertTrue(feed.paused)
        assertTrue(feed.loaded)
        assertEquals(0, feed.newWhilePaused)
        assertEquals(emptyList<String>(), feed.ids())
    }

    @Test
    fun showing_another_folder_empties_the_list_and_keeps_a_pause() {
        val feed = ChangeFeed().read(listOf(event("a"))).pausedFeed().counted().showing("docs")
        assertEquals(emptyList<String>(), feed.ids())
        assertFalse(feed.loaded)
        assertTrue(feed.paused)
        assertEquals(0, feed.newWhilePaused)
    }

    @Test
    fun showing_the_same_folder_keeps_the_list() {
        val feed = ChangeFeed(folder = "docs").read(listOf(event("a")))
        assertEquals(feed, feed.showing("docs"))
    }

    @Test
    fun a_read_keeps_a_listed_change_newer_than_its_newest() {
        val unsaved = event("live", at = "2026-09-30T00:00:05Z")
        val feed = ChangeFeed().read(listOf(event("a"))).arrived(unsaved).read(listOf(event("a")))
        assertEquals(listOf("live", "a"), feed.ids())
    }

    @Test
    fun a_read_drops_a_listed_change_older_than_its_newest() {
        val old = event("old", at = "2026-09-29T00:00:00Z")
        val feed = ChangeFeed().read(listOf(old)).read(listOf(event("a")))
        assertEquals(listOf("a"), feed.ids())
    }

    @Test
    fun a_failed_read_shows_failed_only_before_the_first_load() {
        assertTrue(ChangeFeed().unread().failed)
        assertFalse(ChangeFeed().read(listOf(event("a"))).unread().failed)
    }
}
