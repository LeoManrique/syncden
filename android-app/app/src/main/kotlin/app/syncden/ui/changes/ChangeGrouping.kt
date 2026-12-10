package app.syncden.ui.changes

import app.syncden.contract.ContractCopy
import app.syncden.contract.ContractPolicy
import app.syncden.contract.FileEventInfo
import app.syncden.contract.FileEventType
import app.syncden.ui.basename
import app.syncden.ui.dirname
import app.syncden.ui.fileCount
import app.syncden.ui.fillCopy
import app.syncden.ui.folderCount
import app.syncden.ui.parseInstant
import app.syncden.ui.renameSides
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs

/**
 * Consecutive changes of one kind, in one folder, by one device, each within
 * [ContractPolicy.activityGroupWindow] of the one before, shown as one
 * sentence such as "Modified 3 files". [id] is the oldest change's, so it is
 * stable while newer changes join; [events] are newest first; [distinct] holds
 * the newest visible change per path; [origin] is `null` for this device.
 */
data class ChangeGroup(
    val id: String,
    val events: List<FileEventInfo>,
    val visible: List<FileEventInfo>,
    val distinct: List<FileEventInfo>,
    val origin: String?,
) {
    val newest: FileEventInfo get() = events.first()
    val isSingle: Boolean get() = events.size == 1
    val folderId: String get() = newest.sync_folder
    val kind: FileEventType get() = newest.event_type
    private val hiddenCount: Int get() = events.size - visible.size

    /**
     * What changed, each path once: "sg11.dat", "folder drafts", "3 files".
     * Two files are counted too, so the line fits, and [extra] names them.
     */
    val subject: String
        get() {
            if (distinct.size == 1) {
                val event = distinct[0]
                val name = if (event.event_type == FileEventType.Renamed) renameText(event) else basename(event.relative_path)
                return if (event.is_directory) fillCopy(ContractCopy.activityFolderNamed, "name" to name) else name
            }
            return when {
                distinct.all { it.is_directory } -> folderCount(distinct.size)
                distinct.none { it.is_directory } -> fileCount(distinct.size.toLong())
                // Files and directories together: always two or more.
                else -> fillCopy(ContractCopy.activityItemCount, "count" to distinct.size)
            }
        }

    /** The directory a lone path sits in; empty for several paths or the folder's top. */
    val directory: String
        get() = if (distinct.size == 1) dirname(distinct[0].relative_path) else ""

    /**
     * The rest of the story: how much changed inside a directory, how many
     * times a lone path changed, or the first names of a group the sentence
     * only counts; `null` for nothing.
     */
    val extra: String?
        get() {
            if (distinct.size == 1) {
                return when (hiddenCount) {
                    0 -> if (visible.size == 1) null else fillCopy(ContractCopy.activityTimes, "count" to visible.size)
                    1 -> ContractCopy.activityInsideOne
                    else -> fillCopy(ContractCopy.activityInside, "count" to hiddenCount)
                }
            }
            val names = distinct.take(NAMED).map { basename(it.relative_path) }.sorted().joinToString(", ")
            return if (distinct.size > NAMED) fillCopy(ContractCopy.activityNamesMore, "names" to names) else names
        }

    private companion object {
        /** How many names a group's extra line lists before "…". */
        const val NAMED = 3
    }
}

/** "old → new": the names when only the name changed, the full paths for a move. */
private fun renameText(event: FileEventInfo): String {
    val old = event.old_path ?: return basename(event.relative_path)
    val (from, to) = renameSides(old, event.relative_path)
    return fillCopy(ContractCopy.activityRenamePath, "old" to from, "new" to to)
}

/** One change's full line inside an unfolded group: its path, or a rename's two paths. */
fun pathText(event: FileEventInfo): String {
    val old = event.old_path
    if (event.event_type != FileEventType.Renamed || old == null) return event.relative_path
    return fillCopy(ContractCopy.activityRenamePath, "old" to old, "new" to event.relative_path)
}

/**
 * The device that made [event], or `null` for this one: a change that names
 * no device or names this one, since the relay stamps this device's id on
 * what it hands back of its own changes.
 */
private fun originOf(event: FileEventInfo, thisDevice: String?): String? =
    event.from_device?.takeIf { it.isNotEmpty() && it != thisDevice }

/** A change's time; one the core sent unreadable sorts as [now]. */
fun timeOf(event: FileEventInfo, now: Instant): Instant = parseInstant(event.created_at) ?: now

private fun makeGroup(events: List<FileEventInfo>, origin: String?): ChangeGroup {
    val directories = events.filter { it.is_directory }
    val visible = events.filter { event ->
        directories.none { it.event_id != event.event_id && event.relative_path.startsWith("${it.relative_path}/") }
    }
    val distinct = visible.distinctBy { it.relative_path }
    return ChangeGroup(
        id = events.last().event_id,
        events = events,
        visible = visible,
        distinct = distinct,
        origin = origin,
    )
}

/** [events] (newest first) as groups, newest first. [thisDevice] is `null` until the devices are read. */
fun groupChanges(events: List<FileEventInfo>, thisDevice: String?, now: Instant = Instant.now()): List<ChangeGroup> {
    val window = ContractPolicy.activityGroupWindow.inWholeMilliseconds
    val result = mutableListOf<ChangeGroup>()
    var current = mutableListOf<FileEventInfo>()
    var currentOrigin: String? = null
    for (event in events) {
        val origin = originOf(event, thisDevice)
        val first = current.firstOrNull()
        val joins = first != null &&
            first.sync_folder == event.sync_folder &&
            currentOrigin == origin &&
            first.event_type == event.event_type &&
            abs(timeOf(current.last(), now).toEpochMilli() - timeOf(event, now).toEpochMilli()) <= window
        if (joins) {
            current += event
        } else {
            if (current.isNotEmpty()) result += makeGroup(current, currentOrigin)
            current = mutableListOf(event)
            currentOrigin = origin
        }
    }
    if (current.isNotEmpty()) result += makeGroup(current, currentOrigin)
    return result
}

/** One day's groups under its heading. */
data class ChangeDay(val title: String, val groups: List<ChangeGroup>)

/**
 * The groups under their day's heading, in [zone]: "Today", "Yesterday",
 * then the date ("Monday, Sep 28").
 */
fun groupDays(groups: List<ChangeGroup>, now: Instant, zone: ZoneId = ZoneId.systemDefault()): List<ChangeDay> {
    val today = LocalDate.ofInstant(now, zone)
    val dateFormat = DateTimeFormatter.ofPattern("EEEE, MMM d", Locale.getDefault())
    val result = mutableListOf<ChangeDay>()
    for (group in groups) {
        val day = LocalDate.ofInstant(timeOf(group.newest, now), zone)
        val title = when (day) {
            today -> ContractCopy.activityToday
            today.minusDays(1) -> ContractCopy.activityYesterday
            else -> day.format(dateFormat)
        }
        val last = result.lastOrNull()
        if (last?.title == title) {
            result[result.lastIndex] = last.copy(groups = last.groups + group)
        } else {
            result += ChangeDay(title, listOf(group))
        }
    }
    return result
}

/**
 * A group's second line, parts joined by
 * " · ": the folder's name where the list shows every folder, else the
 * directory of a lone change; the other device's name; then [ChangeGroup.extra].
 */
fun groupLocation(group: ChangeGroup, folderName: String?, deviceName: String?): String =
    buildList {
        if (folderName != null) add(folderName) else group.directory.takeIf { it.isNotEmpty() }?.let(::add)
        deviceName?.let(::add)
        group.extra?.let(::add)
    }.joinToString(" · ")
