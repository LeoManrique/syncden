package app.syncden.ui

import app.syncden.contract.ContractCopy
import app.syncden.contract.EventKind
import app.syncden.contract.FailReason
import app.syncden.contract.FileEventType
import app.syncden.contract.FileStatus
import app.syncden.contract.PendingDownload
import app.syncden.contract.PendingUpload
import app.syncden.ui.components.AppIcon

/**
 * One direction of the queue in the snapshot's order: the rows, oldest first,
 * and [head], the bus head the last snapshot was read at. An event at or below
 * the head is already in the rows; an event with no id always applies.
 * The head is assigned, not maxed, since a restarted core numbers from 1 again.
 */
data class OrderedRows<T>(val rows: List<T> = emptyList(), val head: ULong = 0uL) {
    /**
     * The snapshot [rows] read at [head], replacing everything held. When two
     * rows share a key the first one wins, as in the core's own matching.
     */
    fun seated(rows: List<T>, head: ULong, key: (T) -> QueueKey): OrderedRows<T> =
        OrderedRows(rows.distinctBy(key), head)

    /** Whether an event with [id] is newer than the rows. */
    fun isNewer(id: ULong?): Boolean = id == null || id > head

    /** Replace the row with [row]'s key, or append it: the snapshot's order, oldest first. */
    fun upserted(row: T, key: (T) -> QueueKey): OrderedRows<T> {
        val rowKey = key(row)
        val at = rows.indexOfFirst { key(it) == rowKey }
        val next = if (at >= 0) rows.toMutableList().also { it[at] = row } else rows + row
        return copy(rows = next)
    }

    /** Drop the row with [row]'s key. */
    fun removed(row: T, key: (T) -> QueueKey): OrderedRows<T> {
        val rowKey = key(row)
        return copy(rows = rows.filterNot { key(it) == rowKey })
    }
}

/** A queue row's identity within its list: its folder and its file identity. */
data class QueueKey(val folderId: String, val fileIdentityId: String)

val PendingUpload.queueKey: QueueKey get() = QueueKey(folder_id, file_identity_id)

val PendingDownload.queueKey: QueueKey get() = QueueKey(folder_id, file_identity_id)

/**
 * Both directions of the Sync Queue: each list seated from its snapshot, then
 * edited by the per-row events newer than that snapshot.
 */
data class QueueLists(
    val uploads: OrderedRows<PendingUpload> = OrderedRows(),
    val downloads: OrderedRows<PendingDownload> = OrderedRows(),
) {
    /** Every listed row, both directions: the header pill. */
    val total: Int get() = uploads.rows.size + downloads.rows.size

    /**
     * Every listed row as Sync details lists it: the uploads, then the
     * downloads, each oldest first. The counts and the per-folder rows are
     * folded from it, so a row's group is judged in one place.
     */
    val entries: List<QueueEntry> by lazy {
        uploads.rows.map { row ->
            QueueEntry(
                id = "up:${row.folder_id}:${row.file_identity_id}",
                folderId = row.folder_id,
                path = row.file_path,
                direction = QueueDirection.Upload(row.event_type),
                size = row.file_size,
                status = row.status,
                failReason = row.fail_reason,
            )
        } + downloads.rows.map { row ->
            QueueEntry(
                id = "down:${row.folder_id}:${row.file_identity_id}",
                folderId = row.folder_id,
                path = row.file_path,
                direction = QueueDirection.Download,
                size = row.file_size,
                status = row.status,
                failReason = row.fail_reason,
            )
        }
    }

    /** Each listed row counted in the group its pill names. */
    val counts: QueueCounts by lazy { entries.fold(QueueCounts()) { counts, entry -> counts.plus(entry.group) } }

    /**
     * The listed rows per folder, both directions, built in one pass over the
     * lists. A folder the lists hold nothing of has no entry.
     */
    val byFolder: Map<String, FolderQueue> by lazy {
        val folded = mutableMapOf<String, FolderQueue>()
        for (entry in entries) {
            folded[entry.folderId] = (folded[entry.folderId] ?: FolderQueue()).plus(entry.group)
        }
        folded
    }

    /** [folderId]'s listed rows; none when the lists hold none of it. */
    fun rows(folderId: String): FolderQueue = byFolder[folderId] ?: FolderQueue()

    /**
     * Apply one upload event with bus id [id]: queued, started and failed
     * upsert the row, completed and removed drop it. An event the snapshot
     * already holds changes nothing, and so does a kind that is not one of
     * the five.
     */
    fun withUploadEvent(kind: EventKind, id: ULong?, row: PendingUpload): QueueLists {
        if (!uploads.isNewer(id)) return this
        return when (kind) {
            EventKind.UploadQueued, EventKind.UploadStarted, EventKind.UploadFailed ->
                copy(uploads = uploads.upserted(row) { it.queueKey })
            EventKind.UploadCompleted, EventKind.UploadRemoved ->
                copy(uploads = uploads.removed(row) { it.queueKey })
            else -> this
        }
    }

    /** Apply one download event with bus id [id]: started and failed upsert, completed and removed drop. */
    fun withDownloadEvent(kind: EventKind, id: ULong?, row: PendingDownload): QueueLists {
        if (!downloads.isNewer(id)) return this
        return when (kind) {
            EventKind.DownloadStarted, EventKind.DownloadFailed ->
                copy(downloads = downloads.upserted(row) { it.queueKey })
            EventKind.DownloadCompleted, EventKind.DownloadRemoved ->
                copy(downloads = downloads.removed(row) { it.queueKey })
            else -> this
        }
    }
}

/**
 * The group a queue row's words count it in. [Retrying] rows the core keeps
 * retrying on its own, which Sync details lists under "Couldn't sync";
 * [TooLarge] uploads parked over the plan's per-file limit, which the core
 * does not retry, so they are neither retrying nor moving.
 */
enum class QueueGroup { Uploading, Pending, Downloading, Retrying, TooLarge }

/**
 * An upload parked over the plan's per-file limit: it waits until the limit
 * allows it (the core queues it again on its own) or the file changes.
 */
fun isTooLarge(status: FileStatus, reason: FailReason?): Boolean =
    status == FileStatus.ErrorUpload && reason == FailReason.FileTooLarge

/** The group a row with [status] and [reason] counts in, exhaustive with no fallback. */
fun queueGroup(status: FileStatus, reason: FailReason?): QueueGroup =
    when (status) {
        FileStatus.Uploading -> QueueGroup.Uploading
        FileStatus.Downloading -> QueueGroup.Downloading
        FileStatus.ErrorUpload -> if (isTooLarge(status, reason)) QueueGroup.TooLarge else QueueGroup.Retrying
        FileStatus.ErrorDownload -> QueueGroup.Retrying
        FileStatus.Pending,
        FileStatus.PendingDelete,
        FileStatus.Synced,
        FileStatus.ErrorSave,
        FileStatus.Ignored,
        -> QueueGroup.Pending
    }

/** The queue's rows by the group their pill names; the five always sum to [QueueLists.total]. */
data class QueueCounts(
    val uploading: Int = 0,
    val pending: Int = 0,
    val downloading: Int = 0,
    val retrying: Int = 0,
    val tooLarge: Int = 0,
) {
    fun plus(group: QueueGroup): QueueCounts =
        when (group) {
            QueueGroup.Uploading -> copy(uploading = uploading + 1)
            QueueGroup.Pending -> copy(pending = pending + 1)
            QueueGroup.Downloading -> copy(downloading = downloading + 1)
            QueueGroup.Retrying -> copy(retrying = retrying + 1)
            QueueGroup.TooLarge -> copy(tooLarge = tooLarge + 1)
        }

    /** The rows moving or waiting their turn: every one but the retrying and the too large, which are issues. */
    val moving: Int get() = uploading + pending + downloading
}

/**
 * One folder's listed rows, both directions: [moving] those moving or
 * waiting their turn, [retrying] those the core keeps retrying, [tooLarge]
 * those parked over the plan's per-file limit. A folder row's state reads
 * them.
 */
data class FolderQueue(val moving: Int = 0, val retrying: Int = 0, val tooLarge: Int = 0, val total: Int = 0) {
    fun plus(group: QueueGroup): FolderQueue =
        when (group) {
            QueueGroup.Retrying -> copy(retrying = retrying + 1, total = total + 1)
            QueueGroup.TooLarge -> copy(tooLarge = tooLarge + 1, total = total + 1)
            QueueGroup.Uploading, QueueGroup.Pending, QueueGroup.Downloading ->
                copy(moving = moving + 1, total = total + 1)
        }
}

/** Which way a listed row goes: this device sends a change, or fetches the file. */
sealed interface QueueDirection {
    data class Upload(val event: FileEventType) : QueueDirection

    data object Download : QueueDirection
}

/**
 * One listed row of either queue, as Sync details lists it. [id] holds the
 * direction and the row's key, since an upload and a download of one file
 * are two rows. [size] is unknown for a download until it lands.
 * [failReason] is why a row in error failed, when the core recorded one.
 */
data class QueueEntry(
    val id: String,
    val folderId: String,
    val path: String,
    val direction: QueueDirection,
    val size: Long?,
    val status: FileStatus,
    val failReason: FailReason?,
) {
    val group: QueueGroup get() = queueGroup(status, failReason)
}

/**
 * The listed rows grouped by their pill, in a fixed order, a group with no
 * rows left out: "2 uploading · 5 pending", or "All files synced" with nothing
 * listed. Sync details' header and the syncing status card say it.
 */
fun queueSummary(counts: QueueCounts): String {
    val parts = listOf(
        ContractCopy.queueUploading to counts.uploading,
        ContractCopy.queuePending to counts.pending,
        ContractCopy.queueDownloading to counts.downloading,
        ContractCopy.queueRetrying to counts.retrying,
        ContractCopy.queueTooLarge to counts.tooLarge,
    ).filter { (_, count) -> count > 0 }
    if (parts.isEmpty()) return ContractCopy.queueEmpty
    return parts.joinToString(" · ") { (template, count) -> fillCopy(template, "count" to count) }
}

/** The pill for a queue row's [status], exhaustive with no fallback. */
fun queuePill(status: FileStatus): StatusBadge =
    when (status) {
        FileStatus.Uploading -> StatusBadge(ContractCopy.queuePillUploading, BadgeKind.Accent)
        FileStatus.Downloading -> StatusBadge(ContractCopy.queuePillDownloading, BadgeKind.Download)
        FileStatus.ErrorUpload -> StatusBadge(ContractCopy.queuePillErrorUpload, BadgeKind.Warning)
        FileStatus.ErrorDownload -> StatusBadge(ContractCopy.queuePillErrorDownload, BadgeKind.Warning)
        FileStatus.Pending -> StatusBadge(ContractCopy.queuePillPending, BadgeKind.Neutral)
        FileStatus.PendingDelete -> StatusBadge(ContractCopy.queuePillPendingDelete, BadgeKind.Neutral)
        FileStatus.Synced -> StatusBadge(ContractCopy.queuePillSynced, BadgeKind.Neutral)
        FileStatus.ErrorSave -> StatusBadge(ContractCopy.queuePillErrorSave, BadgeKind.Neutral)
        FileStatus.Ignored -> StatusBadge(ContractCopy.queuePillIgnored, BadgeKind.Neutral)
    }

/** An upload row's verb, exhaustive with no fallback. */
fun queueVerb(type: FileEventType): StatusBadge =
    when (type) {
        FileEventType.Created -> StatusBadge(ContractCopy.queueVerbCreated, BadgeKind.Success, AppIcon.Created)
        FileEventType.Modified -> StatusBadge(ContractCopy.queueVerbModified, BadgeKind.Warning, AppIcon.Modified)
        FileEventType.Deleted -> StatusBadge(ContractCopy.queueVerbDeleted, BadgeKind.Error, AppIcon.Deleted)
        FileEventType.Renamed -> StatusBadge(ContractCopy.queueVerbRenamed, BadgeKind.Info, AppIcon.Renamed)
    }

/** A download row's one fixed style. */
val downloadVerb: StatusBadge = StatusBadge(ContractCopy.queueDownload, BadgeKind.Download, AppIcon.Download)

/** A row the core keeps retrying, either way: Sync details' "Couldn't sync" lead. */
val retryingStyle: StatusBadge = StatusBadge(ContractCopy.syncDetailsRetrying, BadgeKind.Error, AppIcon.Failed)

/**
 * An upload parked over the plan's per-file limit: Sync details' "Too large
 * to sync" lead, a warning, since the file waits rather than fails.
 */
val tooLargeStyle: StatusBadge = StatusBadge(ContractCopy.tooLarge, BadgeKind.Warning, AppIcon.Alert)

/**
 * The plan's per-file limit as the app writes a size, from the relay's
 * [maxFileSize]; `null` while no poll has published one, and for `0`, which
 * is no limit.
 */
fun fileSizeLimit(maxFileSize: Long?): String? = maxFileSize?.takeIf { it > 0 }?.let(::formatSize)

/**
 * Why a row failed, in a few words: a file over the per-file limit names the
 * limit while the relay's [maxFileSize] is known, exhaustive with no
 * fallback.
 */
fun failReasonLabel(reason: FailReason, maxFileSize: Long?): String =
    when (reason) {
        FailReason.FileTooLarge ->
            fileSizeLimit(maxFileSize)?.let { fillCopy(ContractCopy.tooLargeForLimit, "size" to it) }
                ?: ContractCopy.failReasonFileTooLarge
        FailReason.StorageFull -> ContractCopy.failReasonStorageFull
        FailReason.RelayRejected -> ContractCopy.failReasonRelayRejected
        FailReason.Unreadable -> ContractCopy.failReasonUnreadable
        FailReason.RelayUnavailable -> ContractCopy.failReasonRelayUnavailable
        FailReason.DownloadFailed -> ContractCopy.failReasonDownloadFailed
    }
