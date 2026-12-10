package app.syncden.ui.changes

import app.syncden.contract.ContractCopy
import app.syncden.contract.ContractPolicy
import app.syncden.contract.FileEventInfo
import app.syncden.contract.FileEventType
import app.syncden.ui.BadgeKind
import app.syncden.ui.StatusBadge
import app.syncden.ui.components.AppIcon
import java.time.Instant

/**
 * One list of file changes: [folder]'s (every folder's with `null`), the
 * newest [ContractPolicy.activityRingCap], newest first. [paused] freezes the
 * list: live changes only count in [newWhilePaused].
 */
data class ChangeFeed(
    val folder: String? = null,
    val events: List<FileEventInfo> = emptyList(),
    val loaded: Boolean = false,
    val failed: Boolean = false,
    val paused: Boolean = false,
    val newWhilePaused: Int = 0,
) {
    /**
     * Shows [folder] from now on: another folder's changes leave at once and
     * its count restarts; a pause stays on. The caller reads it next.
     */
    fun showing(folder: String?): ChangeFeed =
        if (folder == this.folder) {
            this
        } else {
            copy(folder = folder, events = emptyList(), loaded = false, failed = false, newWhilePaused = 0)
        }

    /** Whether [event] is one of the feed's folder's. */
    fun matches(event: FileEventInfo): Boolean = folder == null || event.sync_folder == folder

    /**
     * A read of the ring, newest first. The core publishes a change before
     * it saves it, so a read can miss changes already listed: those newer
     * than the read's newest stay in front; older ones left the ring.
     */
    fun read(rows: List<FileEventInfo>, now: Instant = Instant.now()): ChangeFeed {
        val readIds = rows.mapTo(HashSet()) { it.event_id }
        val cutoff = rows.firstOrNull()?.let { timeOf(it, now) }
        val unsaved = if (cutoff == null) {
            emptyList()
        } else {
            events.filter { it.event_id !in readIds && timeOf(it, now) >= cutoff }
        }
        return copy(events = (unsaved + rows).distinctBy { it.event_id }.take(CAP), loaded = true, failed = false)
    }

    /** A read failed: shown as failed only when the folder never loaded. */
    fun unread(): ChangeFeed = copy(failed = !loaded)

    /**
     * A live change of the feed's folder on top, trimmed to the cap; only
     * counted while paused. One already listed is not added again.
     */
    fun arrived(event: FileEventInfo): ChangeFeed =
        when {
            !matches(event) -> this
            paused -> counted()
            events.any { it.event_id == event.event_id } -> this
            else -> copy(events = (listOf(event) + events).take(CAP))
        }

    /** A live change this build cannot read: counted while paused, else the caller re-reads. */
    fun counted(): ChangeFeed = copy(newWhilePaused = newWhilePaused + 1)

    fun pausedFeed(): ChangeFeed = copy(paused = true)

    /** Unpaused with the count cleared; the caller re-reads the ring, which holds what arrived. */
    fun resumed(): ChangeFeed = copy(paused = false, newWhilePaused = 0)

    /** A Clear landed: nothing is left, and the feed counts as read. A pause stays on. */
    fun cleared(): ChangeFeed = copy(events = emptyList(), loaded = true, failed = false, newWhilePaused = 0)

    private companion object {
        val CAP = ContractPolicy.activityRingCap.toInt()
    }
}

/** A change's verb, colour and glyph, exhaustive with no fallback. */
fun activityBadge(type: FileEventType): StatusBadge =
    when (type) {
        FileEventType.Created -> StatusBadge(ContractCopy.activityCreated, BadgeKind.Success, AppIcon.Created)
        FileEventType.Modified -> StatusBadge(ContractCopy.activityModified, BadgeKind.Warning, AppIcon.Modified)
        FileEventType.Deleted -> StatusBadge(ContractCopy.activityDeleted, BadgeKind.Error, AppIcon.Deleted)
        FileEventType.Renamed -> StatusBadge(ContractCopy.activityRenamed, BadgeKind.Info, AppIcon.Renamed)
    }
