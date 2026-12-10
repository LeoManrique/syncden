package app.syncden.ui.status

import app.syncden.contract.ConfigDamage
import app.syncden.contract.ContractCopy
import app.syncden.contract.FailReason
import app.syncden.contract.RelayErrorInfo
import app.syncden.ui.QueueEntry
import app.syncden.ui.QueueGroup
import app.syncden.ui.fillCopy
import app.syncden.ui.relayErrorPillLabel
import app.syncden.ui.plan.storagePercent
import app.syncden.ui.plan.storageWarning
import app.syncden.ui.relayOfflinePillLabel
import kotlin.math.roundToInt

/**
 * An issue's kind: what the card's "Also" line and the notice strip hand
 * back to pick one, and what survives a configuration change.
 */
enum class IssueKind {
    ConfigDamaged,
    Account,
    FoldersUnavailable,
    Offline,
    StorageFull,
    Failed,
    TooLarge,
    Paused,
    StorageAlmostFull,
}

/**
 * Something that needs the user, ranked by [rankIssues], most urgent first.
 * Folder ids are in config order.
 */
sealed interface Issue {
    val kind: IssueKind

    /** The configuration file couldn't be used, so no folder syncs until it is repaired. */
    data class ConfigDamaged(val damage: ConfigDamage) : Issue {
        override val kind get() = IssueKind.ConfigDamaged
    }

    /** The relay refused this device (an expired session, a plan limit or another terminal error). */
    data class Account(val error: RelayErrorInfo?) : Issue {
        override val kind get() = IssueKind.Account
    }

    /** Folders whose location can't be watched. */
    data class FoldersUnavailable(val ids: List<String>) : Issue {
        override val kind get() = IssueKind.FoldersUnavailable
    }

    /**
     * No connection; changes wait here and sync on their own later. [since]
     * is the relay's RFC 3339 time, [waiting] the listed queue rows.
     */
    data class Offline(val reason: String?, val since: String?, val waiting: Int) : Issue {
        override val kind get() = IssueKind.Offline
    }

    /**
     * Uploads the account's storage refused ([count] of them). The core keeps
     * retrying them, and they sync once there is room.
     */
    data class StorageFull(val count: Int) : Issue {
        override val kind get() = IssueKind.StorageFull
    }

    /**
     * Files the core keeps retrying, and their folders. A row the storage
     * refused is [StorageFull]'s, not counted here.
     */
    data class Failed(val count: Int, val folders: List<String>) : Issue {
        override val kind get() = IssueKind.Failed
    }

    /** Uploads parked over the plan's per-file limit, and their folders. */
    data class TooLarge(val count: Int, val folders: List<String>) : Issue {
        override val kind get() = IssueKind.TooLarge
    }

    data class Paused(val ids: List<String>) : Issue {
        override val kind get() = IssueKind.Paused
    }

    /**
     * The plan's storage is at or past the warning ([percent] of it used),
     * on any plan; not raised while the storage already refuses uploads.
     */
    data class StorageAlmostFull(val percent: Int) : Issue {
        override val kind get() = IssueKind.StorageAlmostFull
    }
}

/** The issues in rank order, most urgent first. */
fun rankIssues(facts: SyncFacts): List<Issue> =
    buildList {
        facts.damage?.let { add(Issue.ConfigDamaged(it)) }
        val relay = facts.relay
        if (relay?.status == "error") add(Issue.Account(relay.error))
        val unavailable = facts.folderIdsWatching("error")
        if (unavailable.isNotEmpty()) add(Issue.FoldersUnavailable(unavailable))
        val tooLarge = facts.queue.entries.filter { it.group == QueueGroup.TooLarge }
        if (relay?.status == "offline") {
            // A file too large for the plan does not go when the connection
            // comes back, so it is not among the changes waiting for it.
            add(Issue.Offline(relay.offline_reason, relay.offline_since, facts.queue.total - tooLarge.size))
        }
        val (storageFull, failed) =
            facts.queue.entries
                .filter { it.group == QueueGroup.Retrying }
                .partition { it.failReason == FailReason.StorageFull }
        if (storageFull.isNotEmpty()) add(Issue.StorageFull(storageFull.size))
        if (failed.isNotEmpty()) add(Issue.Failed(failed.size, facts.foldersOf(failed)))
        if (tooLarge.isNotEmpty()) add(Issue.TooLarge(tooLarge.size, facts.foldersOf(tooLarge)))
        val paused = facts.folderIdsWatching("paused")
        if (paused.isNotEmpty()) add(Issue.Paused(paused))
        val plan = facts.plan
        if (storageFull.isEmpty() && plan != null && plan.storageWarning()) {
            add(Issue.StorageAlmostFull(plan.storagePercent().roundToInt()))
        }
    }

/** The configured folders [entries] sit in, in config order. */
private fun SyncFacts.foldersOf(entries: List<QueueEntry>): List<String> {
    val ids = entries.mapTo(HashSet()) { it.folderId }
    return folders.map { it.id }.filter { it in ids }
}

/** An error stops syncing or loses a file's change; a warning waits. */
val Issue.isError: Boolean
    get() =
        when (this) {
            is Issue.ConfigDamaged, is Issue.Account, is Issue.FoldersUnavailable, is Issue.StorageFull,
            is Issue.Failed,
            -> true
            is Issue.Offline, is Issue.TooLarge, is Issue.Paused, is Issue.StorageAlmostFull -> false
        }

/**
 * The folders an issue touches, for the rows that fade on Home while the
 * card shows it; `null` when it is not about some folders.
 */
val Issue.folderIds: List<String>?
    get() =
        when (this) {
            is Issue.FoldersUnavailable -> ids
            is Issue.Paused -> ids
            is Issue.Failed -> folders
            is Issue.TooLarge -> folders
            is Issue.ConfigDamaged, is Issue.Account, is Issue.Offline, is Issue.StorageFull,
            is Issue.StorageAlmostFull,
            -> null
        }

/** The few words the card's "Also" line says about an issue, its folders by name. */
fun Issue.short(facts: SyncFacts): String =
    when (this) {
        is Issue.ConfigDamaged -> ContractCopy.statusConfigDamaged
        is Issue.Account -> relayErrorPillLabel(error?.code)
        is Issue.FoldersUnavailable ->
            if (ids.size == 1) {
                fillCopy(ContractCopy.statusFolderUnavailable, "name" to facts.nameOf(ids[0]))
            } else {
                fillCopy(ContractCopy.statusFoldersUnavailable, "count" to ids.size)
            }
        is Issue.Offline -> relayOfflinePillLabel(reason)
        is Issue.StorageFull -> ContractCopy.statusStorageFull
        is Issue.Failed -> filesFailed(count)
        is Issue.TooLarge -> filesTooLarge(count)
        is Issue.Paused ->
            if (ids.size == 1) {
                fillCopy(ContractCopy.statusFolderPaused, "name" to facts.nameOf(ids[0]))
            } else {
                fillCopy(ContractCopy.statusFoldersPaused, "count" to ids.size)
            }
        is Issue.StorageAlmostFull -> fillCopy(ContractCopy.statusStorageAlmostFull, "percent" to percent)
    }

/**
 * What the app is doing when no issue needs the user, in the order it is
 * judged. [Syncing] counts the listed queue rows that are neither retrying
 * nor too large.
 */
sealed interface CalmState {
    data object NoFolders : CalmState

    data class Syncing(val files: Int) : CalmState

    data object UpToDate : CalmState

    data object Connecting : CalmState

    data object Disconnected : CalmState
}

fun calmState(facts: SyncFacts): CalmState {
    if (facts.folders.isEmpty()) return CalmState.NoFolders
    return when (facts.relay?.status) {
        "connected" -> {
            val moving = facts.queue.counts.moving
            if (moving > 0) CalmState.Syncing(moving) else CalmState.UpToDate
        }
        "connecting" -> CalmState.Connecting
        else -> CalmState.Disconnected
    }
}

/**
 * The Home tab's dot: the top issue's tone, the busy tone while files move
 * or the relay ([relayStatus]) is being reached, with folders or none,
 * nothing otherwise.
 */
fun homeDot(issues: List<Issue>, calm: CalmState, relayStatus: String?): StatusTone? {
    val top = issues.firstOrNull()
    if (top != null) return if (top.isError) StatusTone.Error else StatusTone.Warning
    return if (calm is CalmState.Syncing || relayStatus == "connecting") StatusTone.Busy else null
}

/**
 * The issue the slim notice shows away from Home: the most urgent one that
 * stops every folder. A folder's own issue shows on its folder instead.
 */
fun noticeIssue(issues: List<Issue>): Issue? =
    issues.firstOrNull {
        when (it) {
            is Issue.ConfigDamaged, is Issue.Account, is Issue.Offline -> true
            // The storage refusing uploads stops no download and no folder's
            // watch: Home's dot and card say it.
            is Issue.FoldersUnavailable, is Issue.StorageFull, is Issue.Failed, is Issue.TooLarge, is Issue.Paused,
            is Issue.StorageAlmostFull,
            -> false
        }
    }

/**
 * The issue Home's card shows: the one the user picked ([picked]) while it
 * lasts, else the most urgent.
 */
fun focusedIssue(issues: List<Issue>, picked: IssueKind?): Issue? =
    issues.firstOrNull { it.kind == picked } ?: issues.firstOrNull()
