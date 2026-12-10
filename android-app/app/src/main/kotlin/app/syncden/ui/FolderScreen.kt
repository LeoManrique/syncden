package app.syncden.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.syncden.contract.ContractCopy
import app.syncden.contract.ContractPolicy
import app.syncden.contract.FolderInfo
import app.syncden.contract.SyncStats
import app.syncden.ui.changes.ChangeFeedViewModel
import app.syncden.ui.changes.ChangeInspectorSheet
import app.syncden.ui.changes.ChangeList
import app.syncden.ui.changes.ChangeListContext
import app.syncden.ui.changes.groupChanges
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.BannerKind
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.InlineBanner
import app.syncden.ui.components.InlineError
import app.syncden.ui.devices.Devices
import app.syncden.ui.files.FileRef
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.status.FolderMark
import app.syncden.ui.status.SyncFacts
import app.syncden.ui.status.name
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/** What a folder's page does besides showing it: each leads somewhere or asks the core. */
class FolderActions(
    val setPaused: (Boolean) -> Unit,
    val onOptions: () -> Unit,
    val onSeeAll: () -> Unit,
    val onSyncDetails: () -> Unit,
    val onShowFile: (FileRef) -> Unit,
)

/**
 * A folder's page: its state and size, where it lives, Pause or Resume, why
 * it can't sync when it can't, then its latest changes; Options sits in the
 * top bar. [folder] is `null` once the configuration no longer lists it,
 * while the shell takes the page away.
 */
@Composable
fun FolderScreen(
    back: Back,
    folder: FolderInfo?,
    facts: SyncFacts,
    summary: SyncStats?,
    pause: PauseState,
    devices: Devices,
    changes: ChangeFeedViewModel,
    actions: FolderActions,
) {
    val tokens = LocalTokens.current
    if (folder == null) {
        PageScaffold(title = "", back = back) {}
        return
    }
    PageScaffold(
        title = folder.name,
        back = back,
        actions = {
            Text(
                ContractCopy.folderPageTabOptions,
                color = tokens.accentPrimary,
                fontSize = Metrics.fontBody,
                modifier = Modifier
                    .minimumInteractiveComponentSize()
                    .clickable(role = Role.Button, onClick = actions.onOptions)
                    .padding(horizontal = 8.dp, vertical = 12.dp),
            )
        },
    ) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
        ) {
            val mark = facts.markOf(folder.id)
            Header(folder, mark, summary, paused = facts.statuses[folder.id]?.status == "paused", pause, actions)
            Problems(facts, folder.id, mark, actions.onSyncDetails)
            Changes(devices, changes, actions.onSeeAll, actions.onShowFile)
        }
    }
}

/** The state and size on one line, the path, then Pause or Resume and what its request left. */
@Composable
private fun Header(folder: FolderInfo, mark: FolderMark, summary: SyncStats?, paused: Boolean, pause: PauseState, actions: FolderActions) {
    val tokens = LocalTokens.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            FolderStateLabel(mark)
            folderSizeLine(summary)?.let {
                Text("· $it", color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        SelectionContainer {
            Text(folder.path, color = tokens.textFaint, fontSize = Metrics.fontCaption, maxLines = 3, overflow = TextOverflow.MiddleEllipsis)
        }
        val busy = folder.id in pause.busy
        ActionButton(
            text = if (paused) ContractCopy.homeResume else ContractCopy.foldersPause,
            onClick = { actions.setPaused(!paused) },
            kind = if (paused) ButtonKind.Primary else ButtonKind.Secondary,
            icon = if (paused) AppIcon.Play else AppIcon.Pause,
            enabled = !busy,
            modifier = Modifier.fillMaxWidth(),
        )
        pause.errors[folder.id]?.let { InlineError(it.message) }
    }
}

/**
 * Why the folder can't be watched, the files that keep failing and those too
 * large for the plan, each where it is fixed. The file banners show while the
 * folder's state is about its files, not while a pause or a refused device
 * stops it, and both show when both apply.
 */
@Composable
private fun Problems(facts: SyncFacts, folderId: String, mark: FolderMark, onSyncDetails: () -> Unit) {
    val watch = facts.statuses[folderId]
    watchExplanation(watch?.status, watch?.reason)?.let { explanation ->
        val onlyScans = watch?.status == "degraded" || watch?.status == "unarmed"
        InlineBanner(if (onlyScans) BannerKind.Warning else BannerKind.Error, AppIcon.Alert, explanation)
    }
    if (mark !is FolderMark.Failed && mark !is FolderMark.TooLarge) return
    val rows = facts.queue.rows(folderId)
    if (rows.retrying > 0) {
        val message =
            if (rows.retrying == 1) ContractCopy.folderPageFailedOne else fillCopy(ContractCopy.folderPageFailed, "count" to rows.retrying)
        FilesBanner(BannerKind.Error, message, onSyncDetails)
    }
    if (rows.tooLarge > 0) {
        val message =
            if (rows.tooLarge == 1) ContractCopy.folderPageTooLargeOne else fillCopy(ContractCopy.folderPageTooLarge, "count" to rows.tooLarge)
        FilesBanner(BannerKind.Warning, message, onSyncDetails)
    }
}

/** A banner about some of the folder's files, with the way to them in Sync details. */
@Composable
private fun FilesBanner(kind: BannerKind, message: String, onSyncDetails: () -> Unit) {
    val tokens = LocalTokens.current
    InlineBanner(kind, AppIcon.Alert, message) {
        Text(
            ContractCopy.folderPageShow,
            color = tokens.accentPrimary,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
            modifier = Modifier
                .minimumInteractiveComponentSize()
                .clickable(role = Role.Button, onClick = onSyncDetails)
                .padding(horizontal = 10.dp, vertical = 12.dp),
        )
    }
}

/**
 * The folder's latest [ContractPolicy.changesTabGroups] change groups, from
 * any device, and the way to all of them in Activity when there are more. A
 * picked change shows its details in a sheet.
 */
@Composable
private fun Changes(
    devices: Devices,
    changes: ChangeFeedViewModel,
    onSeeAll: () -> Unit,
    onShowFile: (FileRef) -> Unit,
) {
    val tokens = LocalTokens.current
    val state by changes.state.collectAsStateWithLifecycle()
    // The page stays on its stack under the pages pushed over it, so its
    // feed reads again each time it shows: a Clear in Activity sends no event.
    LaunchedEffect(changes) { changes.reread() }
    val feed = state.feed
    val now = rememberTick()
    val groups = remember(feed.events, devices.thisDeviceId) { groupChanges(feed.events, devices.thisDeviceId) }
    val shown = groups.take(ContractPolicy.changesTabGroups.toInt())
    var selection by rememberSaveable { mutableStateOf<String?>(null) }
    Text(
        ContractCopy.folderPageTabChanges,
        color = tokens.textMuted,
        fontSize = Metrics.fontLabel,
        fontWeight = FontWeight.Medium,
        modifier = Modifier.padding(start = 4.dp, top = 4.dp),
    )
    when {
        feed.failed -> LoadFailed(ContractCopy.activityLoadFailed, onRetry = changes::retry)
        !feed.loaded -> CircularProgressIndicator(Modifier.padding(top = 8.dp))
        shown.isEmpty() -> EmptyCard(AppIcon.Activity, ContractCopy.activityChangesEmptyTitle, ContractCopy.activityChangesEmptyBody)
        else -> {
            val context = ChangeListContext(
                folderName = null,
                deviceName = devices::label,
                selection = selection,
                onSelect = { selection = it },
            )
            ChangeList(shown, context, now)
            val shownCount = shown.sumOf { it.events.size }
            if (feed.events.size > shownCount || feed.events.size >= ContractPolicy.activityRingCap) {
                Text(
                    ContractCopy.activitySeeAll,
                    color = tokens.accentPrimary,
                    fontSize = Metrics.fontLabel,
                    fontWeight = FontWeight.Medium,
                    modifier = Modifier
                        .minimumInteractiveComponentSize()
                        .clickable(role = Role.Button, onClick = onSeeAll)
                        .padding(horizontal = 4.dp, vertical = 8.dp),
                )
            }
        }
    }
    // The pick is looked up in the changes listed now: one cleared away, or
    // pushed past the latest groups, closes its details.
    shown.firstNotNullOfOrNull { group -> group.events.firstOrNull { it.event_id == selection } }?.let { picked ->
        ChangeInspectorSheet(
            picked,
            devices,
            folderName = null,
            // The sheet closes as it leaves, so coming back finds the page.
            onShowFile = { ref ->
                selection = null
                onShowFile(ref)
            },
            onDismiss = { selection = null },
        )
    }
}
