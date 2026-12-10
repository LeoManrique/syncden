package app.syncden.ui.status

import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderWatchStatus
import app.syncden.ui.BadgeKind
import app.syncden.ui.FolderQueue
import app.syncden.ui.components.AppIcon
import app.syncden.ui.fillCopy
import app.syncden.ui.watchStatusLabel

/**
 * A folder's state as its Home row says it: a small mark and a few words.
 * Judged in the order of [folderMark]; the counts are the folder's listed
 * queue rows.
 */
sealed interface FolderMark {
    data object UpToDate : FolderMark

    /** Rows moving or waiting their turn. */
    data class Syncing(val files: Int) : FolderMark

    /** Offline with rows waiting. */
    data class Waiting(val changes: Int) : FolderMark

    /** Rows the core keeps retrying. */
    data class Failed(val files: Int) : FolderMark

    /** Uploads parked over the plan's per-file limit; they wait, so a warning. */
    data class TooLarge(val files: Int) : FolderMark

    data object Paused : FolderMark

    /** The folder's location is gone. */
    data object Missing : FolderMark

    /** Nothing watches the folder, for another reason. */
    data object Unavailable : FolderMark

    /** The relay refused this device, so every folder stops. */
    data object Stopped : FolderMark

    /** Offline with nothing waiting, so not known to be up to date. */
    data object Offline : FolderMark

    /** Reaching the relay; the last known state no longer counts. */
    data object Connecting : FolderMark

    /** Not connected and not trying. */
    data object Disconnected : FolderMark

    /** Watched by periodic scans (`degraded`) or on demand (`unarmed`). */
    data class Limited(val status: String) : FolderMark
}

/**
 * A folder's state: its own watch status first (paused, unwatchable), then
 * the relay refusing the device, then its retrying rows, then its rows too
 * large for the plan, then the connection ([relayStatus], the relay's
 * `status`), then whether rows move, and last a watch that only scans.
 */
fun folderMark(watch: FolderWatchStatus?, relayStatus: String?, rows: FolderQueue): FolderMark {
    val watchStatus = watch?.status
    when (watchStatus) {
        "paused" -> return FolderMark.Paused
        "error" -> return if (watch.reason == "root missing") FolderMark.Missing else FolderMark.Unavailable
    }
    if (relayStatus == "error") return FolderMark.Stopped
    if (rows.retrying > 0) return FolderMark.Failed(rows.retrying)
    if (rows.tooLarge > 0) return FolderMark.TooLarge(rows.tooLarge)
    when (relayStatus) {
        "connected" -> Unit
        "connecting" -> return FolderMark.Connecting
        "offline" -> return if (rows.total > 0) FolderMark.Waiting(rows.total) else FolderMark.Offline
        else -> return FolderMark.Disconnected
    }
    if (rows.moving > 0) return FolderMark.Syncing(rows.moving)
    if (watchStatus == "degraded" || watchStatus == "unarmed") return FolderMark.Limited(watchStatus)
    return FolderMark.UpToDate
}

/** The mark's few words. */
val FolderMark.words: String
    get() =
        when (this) {
            FolderMark.UpToDate -> ContractCopy.statusUpToDate
            is FolderMark.Syncing -> syncingWords(files)
            is FolderMark.Waiting -> changesWaiting(changes)
            is FolderMark.Failed -> filesFailed(files)
            is FolderMark.TooLarge -> filesTooLarge(files)
            FolderMark.Paused -> ContractCopy.watchBadgePaused
            FolderMark.Missing -> ContractCopy.foldersMissing
            FolderMark.Unavailable -> ContractCopy.watchBadgeError
            FolderMark.Stopped -> ContractCopy.foldersStopped
            FolderMark.Offline -> ContractCopy.relayOfflinePillOther
            FolderMark.Connecting -> ContractCopy.relayPillConnecting
            FolderMark.Disconnected -> ContractCopy.relayPillDisconnected
            is FolderMark.Limited -> watchStatusLabel(status) ?: ContractCopy.watchBadgeDegraded
        }

/** The mark's glyph; a syncing one spins. */
val FolderMark.icon: AppIcon
    get() =
        when (this) {
            FolderMark.UpToDate -> AppIcon.Check
            is FolderMark.Syncing -> AppIcon.Sync
            is FolderMark.Waiting -> AppIcon.History
            is FolderMark.Failed, is FolderMark.TooLarge, FolderMark.Missing, FolderMark.Unavailable -> AppIcon.Alert
            FolderMark.Paused -> AppIcon.Pause
            FolderMark.Stopped -> AppIcon.Forbid
            FolderMark.Offline, FolderMark.Connecting, FolderMark.Disconnected -> AppIcon.Cloud
            is FolderMark.Limited -> AppIcon.Info
        }

/** The mark's colour. */
val FolderMark.kind: BadgeKind
    get() =
        when (this) {
            FolderMark.UpToDate -> BadgeKind.Success
            is FolderMark.Syncing -> BadgeKind.Accent
            is FolderMark.Waiting, is FolderMark.TooLarge, FolderMark.Paused, is FolderMark.Limited -> BadgeKind.Warning
            is FolderMark.Failed, FolderMark.Missing, FolderMark.Unavailable -> BadgeKind.Error
            FolderMark.Stopped, FolderMark.Offline, FolderMark.Connecting, FolderMark.Disconnected -> BadgeKind.Neutral
        }

/**
 * The words' colour: a state that wants a look reads in the mark's colour,
 * a healthy or greyed-out one stays muted.
 */
val FolderMark.wordsKind: BadgeKind
    get() =
        when (this) {
            FolderMark.UpToDate, FolderMark.Stopped, FolderMark.Offline, FolderMark.Connecting,
            FolderMark.Disconnected,
            -> BadgeKind.Neutral
            is FolderMark.Syncing, is FolderMark.Waiting, is FolderMark.Failed, is FolderMark.TooLarge, FolderMark.Paused,
            FolderMark.Missing, FolderMark.Unavailable, is FolderMark.Limited,
            -> kind
        }

/** Reaching the relay greys the folder's name out until it is back. */
val FolderMark.dimsName: Boolean
    get() = this == FolderMark.Connecting

/** "Syncing 1 file", "Syncing 8 files". */
internal fun syncingWords(files: Int): String =
    if (files == 1) ContractCopy.statusSyncingFile else fillCopy(ContractCopy.statusSyncingFiles, "count" to files)

/** "1 change waiting", "3 changes waiting". */
internal fun changesWaiting(changes: Int): String =
    if (changes == 1) ContractCopy.homeChangeWaiting else fillCopy(ContractCopy.homeChangesWaiting, "count" to changes)

/** "1 file couldn't sync", "3 files couldn't sync". */
internal fun filesFailed(files: Int): String =
    if (files == 1) ContractCopy.statusFileFailed else fillCopy(ContractCopy.statusFilesFailed, "count" to files)

/** "1 file is too large to sync", "3 files are too large to sync". */
internal fun filesTooLarge(files: Int): String =
    if (files == 1) ContractCopy.statusFileTooLarge else fillCopy(ContractCopy.statusFilesTooLarge, "count" to files)
