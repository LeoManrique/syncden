package app.syncden.ui.status

import app.syncden.contract.ContractCopy
import app.syncden.contract.RelayErrorInfo
import app.syncden.ui.components.AppIcon
import app.syncden.ui.configDamageBody
import app.syncden.ui.fileSizeLimit
import app.syncden.ui.fillCopy
import app.syncden.ui.formatSize
import app.syncden.ui.formatTime
import app.syncden.ui.joinNames
import app.syncden.ui.planTitle
import app.syncden.ui.queueSummary
import app.syncden.ui.watchExplanation

/**
 * How a status reads: an error or a warning for an issue; [Busy] while
 * connecting or while files move (a spinner instead of a mark); [Fine] when
 * up to date; [Quiet] with nothing to judge.
 */
enum class StatusTone { Error, Warning, Busy, Fine, Quiet }

/** The one button that fixes an issue, which Home's card performs. */
sealed interface IssueAction {
    /** Signs out, so the sign-in screen opens. */
    data object SignInAgain : IssueAction

    /** The web dashboard's devices, in the browser. */
    data object ManageDevices : IssueAction

    /** The web dashboard's Plan & billing page, in the browser. */
    data object ManagePlan : IssueAction

    /** Sync details, where the retrying and the too-large files are. */
    data class ShowFiles(val count: Int) : IssueAction

    data class Resume(val ids: List<String>) : IssueAction

    /** The folder's page, for one folder that can't be watched. */
    data class ShowFolder(val id: String) : IssueAction

    /** Settings, whose Connection section says what the relay answered. */
    data object ShowConnection : IssueAction
}

val IssueAction.label: String
    get() =
        when (this) {
            IssueAction.SignInAgain -> ContractCopy.homeSignInAgain
            IssueAction.ManageDevices -> ContractCopy.homeManageDevices
            IssueAction.ManagePlan -> ContractCopy.homeManagePlan
            is IssueAction.ShowFiles -> if (count == 1) ContractCopy.homeShowFile else ContractCopy.homeShowFiles
            is IssueAction.Resume -> ContractCopy.homeResume
            is IssueAction.ShowFolder -> ContractCopy.homeShowFolder
            IssueAction.ShowConnection -> ContractCopy.homeShowConnection
        }

/**
 * What Home's status card says: an issue, or the calm state, in the same
 * box. [detail] is a muted technical line (a path, the core's own error),
 * [notes] muted plain lines (since when, how much waits, which folders).
 * [showsProgress] adds the sliding bar and the Details link while files
 * move; [showsFacts] the facts line, hidden while nothing can be counted.
 */
data class StatusCardContent(
    val tone: StatusTone,
    val icon: AppIcon,
    val title: String,
    val body: String,
    val detail: String? = null,
    val notes: List<String> = emptyList(),
    val action: IssueAction? = null,
    val showsProgress: Boolean = false,
    val showsFacts: Boolean = true,
)

/** The card for [focused], or for the calm state when there is no issue. */
fun statusCard(focused: Issue?, facts: SyncFacts): StatusCardContent =
    if (focused != null) issueCard(focused, facts) else calmCard(calmState(facts), facts)

private fun calmCard(calm: CalmState, facts: SyncFacts): StatusCardContent =
    when (calm) {
        CalmState.NoFolders -> StatusCardContent(
            StatusTone.Quiet,
            AppIcon.Folder,
            ContractCopy.homeNothingYetTitle,
            ContractCopy.homeNothingYetBody,
            showsFacts = false,
        )
        is CalmState.Syncing -> StatusCardContent(
            StatusTone.Busy,
            AppIcon.Sync,
            syncingWords(calm.files),
            queueSummary(facts.queue.counts),
            showsProgress = true,
        )
        CalmState.UpToDate -> {
            val count = facts.folders.size
            StatusCardContent(
                StatusTone.Fine,
                AppIcon.Check,
                ContractCopy.homeUpToDateTitle,
                if (count == 1) {
                    ContractCopy.homeUpToDateBodyOne
                } else {
                    fillCopy(ContractCopy.homeUpToDateBodyMany, "count" to count)
                },
            )
        }
        CalmState.Connecting -> StatusCardContent(
            StatusTone.Busy,
            AppIcon.Sync,
            ContractCopy.relayPillConnecting,
            ContractCopy.homeConnectingBody,
        )
        CalmState.Disconnected -> StatusCardContent(
            StatusTone.Quiet,
            AppIcon.Cloud,
            ContractCopy.relayPillDisconnected,
            ContractCopy.homeDisconnectedBody,
        )
    }

private fun issueCard(issue: Issue, facts: SyncFacts): StatusCardContent =
    when (issue) {
        // No action: the file sits in the app's private storage, out of
        // reach of an editor, so the card says what is wrong and where.
        is Issue.ConfigDamaged -> StatusCardContent(
            StatusTone.Error,
            AppIcon.ConfigFile,
            ContractCopy.configDamageHeadline,
            "${configDamageBody(issue.damage)} ${ContractCopy.configDamagePreserved}",
            detail = "${issue.damage.path}\n${issue.damage.detail}",
            showsFacts = false,
        )
        is Issue.Account -> accountCard(issue.error)
        is Issue.FoldersUnavailable -> unavailableCard(issue, facts)
        is Issue.Offline -> offlineCard(issue)
        is Issue.StorageFull -> StatusCardContent(
            StatusTone.Error,
            AppIcon.Cloud,
            ContractCopy.homeStorageFullTitle,
            ContractCopy.homeStorageFullBody,
            action = IssueAction.ManagePlan,
        )
        is Issue.Failed -> StatusCardContent(
            StatusTone.Error,
            AppIcon.Alert,
            issue.short(facts),
            ContractCopy.homeFailedBody,
            notes = affects(issue.folders, facts),
            action = IssueAction.ShowFiles(issue.count),
        )
        is Issue.TooLarge -> StatusCardContent(
            StatusTone.Warning,
            AppIcon.Alert,
            issue.short(facts),
            tooLargeBody(facts.relay?.upgrade_raises_max_file_size == true, facts.relay?.max_file_size),
            notes = affects(issue.folders, facts),
            action = IssueAction.ShowFiles(issue.count),
        )
        is Issue.Paused -> pausedCard(issue, facts)
        is Issue.StorageAlmostFull -> StatusCardContent(
            StatusTone.Warning,
            AppIcon.Cloud,
            ContractCopy.homeStorageTitle,
            fillCopy(
                ContractCopy.homeStorageBody,
                "percent" to issue.percent,
                "quota" to formatSize(facts.plan?.storage_bytes_quota ?: 0),
                "plan" to planTitle(facts.plan?.plan_name.orEmpty(), facts.plan?.plan_id.orEmpty()),
            ),
            action = IssueAction.ManagePlan,
        )
    }

/**
 * Why too-large files wait, naming an upgrade when a larger plan
 * ([upgradeRaises]) would take them, then the plan's limit while the relay
 * ([maxFileSize]) has published one.
 */
private fun tooLargeBody(upgradeRaises: Boolean, maxFileSize: Long?): String {
    val body = if (upgradeRaises) ContractCopy.homeTooLargeBodyUpgrade else ContractCopy.homeTooLargeBody
    val limit = fileSizeLimit(maxFileSize) ?: return body
    return "$body ${fillCopy(ContractCopy.homeTooLargeLimit, "size" to limit)}"
}

/**
 * A relay refusal in the card's words. The core's message shows only for
 * an error the app has no words of its own for, whose card leads to the
 * connection's details.
 */
private fun accountCard(error: RelayErrorInfo?): StatusCardContent =
    when (error?.code) {
        "unauthorized" -> StatusCardContent(
            StatusTone.Error,
            AppIcon.Account,
            ContractCopy.homeSessionExpiredTitle,
            ContractCopy.homeSessionExpiredBody,
            action = IssueAction.SignInAgain,
        )
        "device_limit_exceeded" -> StatusCardContent(
            StatusTone.Error,
            AppIcon.Device,
            ContractCopy.relayErrorHeadlineDeviceLimit,
            ContractCopy.homeDeviceLimitBody,
            action = IssueAction.ManageDevices,
        )
        else -> StatusCardContent(
            StatusTone.Error,
            AppIcon.Alert,
            ContractCopy.relayErrorHeadlineOther,
            ContractCopy.homeRelayErrorBody,
            detail = error?.message?.takeIf { it.isNotEmpty() },
            action = IssueAction.ShowConnection,
        )
    }

/** One folder gets its own explanation and its path; several are named under the body. */
private fun unavailableCard(issue: Issue.FoldersUnavailable, facts: SyncFacts): StatusCardContent {
    if (issue.ids.size == 1) {
        val id = issue.ids[0]
        val watch = facts.statuses[id]
        return StatusCardContent(
            StatusTone.Error,
            AppIcon.Folder,
            issue.short(facts),
            watchExplanation("error", watch?.reason) ?: ContractCopy.watchExplainError,
            detail = facts.folders.firstOrNull { it.id == id }?.path,
            action = IssueAction.ShowFolder(id),
        )
    }
    return StatusCardContent(
        StatusTone.Error,
        AppIcon.Folder,
        issue.short(facts),
        ContractCopy.homeFoldersUnavailableBody,
        notes = affects(issue.ids, facts),
    )
}

/** Since when, and how much waits, on one line. */
private fun offlineCard(issue: Issue.Offline): StatusCardContent {
    val parts = buildList {
        issue.since?.let(::formatTime)?.let { add(fillCopy(ContractCopy.homeOfflineSince, "time" to it)) }
        if (issue.waiting > 0) add(changesWaiting(issue.waiting))
    }
    val server = issue.reason == "server"
    return StatusCardContent(
        StatusTone.Warning,
        AppIcon.Cloud,
        if (server) ContractCopy.homeOfflineTitleServer else ContractCopy.homeOfflineTitleOther,
        if (server) ContractCopy.homeOfflineBodyServer else ContractCopy.homeOfflineBodyOther,
        notes = if (parts.isEmpty()) emptyList() else listOf(parts.joinToString(" · ")),
    )
}

private fun pausedCard(issue: Issue.Paused, facts: SyncFacts): StatusCardContent {
    val one = issue.ids.size == 1
    return StatusCardContent(
        StatusTone.Warning,
        AppIcon.Pause,
        if (one) {
            fillCopy(ContractCopy.homePausedTitleOne, "name" to facts.nameOf(issue.ids[0]))
        } else {
            fillCopy(ContractCopy.homePausedTitleMany, "count" to issue.ids.size)
        },
        if (one) {
            ContractCopy.homePausedBodyOne
        } else {
            fillCopy(ContractCopy.homePausedBodyMany, "names" to joinNames(issue.ids.map(facts::nameOf)))
        },
        action = IssueAction.Resume(issue.ids),
    )
}

/**
 * "Affects tesis and notes" when an issue touches some folders but not all;
 * nothing when it touches every one, since the card says so.
 */
private fun affects(ids: List<String>, facts: SyncFacts): List<String> {
    if (ids.isEmpty() || ids.size >= facts.folders.size) return emptyList()
    return listOf(fillCopy(ContractCopy.homeAffects, "names" to joinNames(ids.map(facts::nameOf))))
}
