package app.syncden.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderInfo
import app.syncden.ui.changes.ChangeFeedViewModel
import app.syncden.ui.changes.ChangeInspectorSheet
import app.syncden.ui.changes.ChangeList
import app.syncden.ui.changes.ChangeListContext
import app.syncden.ui.changes.groupChanges
import app.syncden.ui.changes.groupDays
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.FilterChip
import app.syncden.ui.components.FilterChipRow
import app.syncden.ui.components.InlineError
import app.syncden.ui.devices.Devices
import app.syncden.ui.files.FileRef
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.status.name
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * The Activity tab: the file changes, local and remote, as grouped sentences
 * under their day, newest first, with Pause, Clear and a folder filter.
 * [filter] is the folder shown (`null` for every folder). A picked change
 * shows its details in a sheet; [onShowFile] opens the Files tab on its file.
 */
@Composable
fun ActivityScreen(
    model: ChangeFeedViewModel,
    filter: String?,
    onFilter: (String?) -> Unit,
    folders: List<FolderInfo>,
    devices: Devices,
    onShowFile: (FileRef) -> Unit,
) {
    val tokens = LocalTokens.current
    val state by model.state.collectAsStateWithLifecycle()
    val feed = state.feed
    val now = rememberTick()
    LaunchedEffect(filter) { model.show(filter) }

    var selection by rememberSaveable(filter) { mutableStateOf<String?>(null) }

    val names = remember(folders) { folders.associate { it.id to it.name } }
    val folderName = { id: String -> names[id] ?: id }
    val context = ChangeListContext(
        folderName = if (filter == null) folderName else null,
        deviceName = devices::label,
        selection = selection,
        onSelect = { selection = it },
    )
    val days = remember(feed.events, devices.thisDeviceId, now) {
        groupDays(groupChanges(feed.events, devices.thisDeviceId, now), now)
    }

    PageScaffold(title = ContractCopy.shellPageActivity) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (feed.paused) ContractCopy.activityPaused else ContractCopy.activitySubtitleLive,
                color = tokens.textMuted,
                fontSize = Metrics.fontLabel,
                modifier = Modifier.weight(1f),
            )
            ActionButton(
                text = if (feed.paused) ContractCopy.activityResume else ContractCopy.activityPause,
                onClick = model::togglePaused,
                kind = ButtonKind.Ghost,
                icon = if (feed.paused) AppIcon.Play else AppIcon.Pause,
                clickLabel = if (feed.paused) ContractCopy.activityResumeHelp else ContractCopy.activityPauseHelp,
            )
            ActionButton(
                text = ContractCopy.activityClear,
                onClick = model::clear,
                kind = ButtonKind.Ghost,
                icon = AppIcon.Trash,
                enabled = feed.events.isNotEmpty() && !state.clearing,
                clickLabel = folders.firstOrNull { it.id == filter }?.let { fillCopy(ContractCopy.activityClearFolderHelp, "name" to it.name) }
                    ?: ContractCopy.activityClearHelp,
            )
        }
        FolderFilter(folders, filter, onFilter)
        if (feed.paused) PausedLine(feed.newWhilePaused)
        state.clearError?.let { InlineError(it) }
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            when {
                feed.failed -> LoadFailed(ContractCopy.activityLoadFailed, onRetry = model::retry)
                !feed.loaded -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally).padding(top = 24.dp))
                days.isEmpty() -> EmptyCard(AppIcon.Activity, ContractCopy.activityEmptyTitle, ContractCopy.activityEmptyBody)
                else -> for (day in days) {
                    Text(
                        day.title,
                        color = tokens.textMuted,
                        fontSize = Metrics.fontLabel,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.padding(start = 4.dp, top = 6.dp),
                    )
                    ChangeList(day.groups, context, now)
                }
            }
        }
    }
    // The pick is looked up in the feed as it is now: a change cleared away closes its details.
    feed.events.firstOrNull { it.event_id == selection }?.let { picked ->
        ChangeInspectorSheet(
            picked,
            devices,
            folderName = folderName(picked.sync_folder),
            // The sheet closes as it leaves, so coming back finds the feed.
            onShowFile = { ref: FileRef ->
                selection = null
                onShowFile(ref)
            }.takeIf { picked.sync_folder in names },
            onDismiss = { selection = null },
        )
    }
}

/** "All folders", then each folder by name, scrolling sideways. */
@Composable
private fun FolderFilter(folders: List<FolderInfo>, filter: String?, onFilter: (String?) -> Unit) {
    if (folders.isEmpty()) return
    FilterChipRow {
        FilterChip(ContractCopy.activityAllFolders, selected = filter == null) { onFilter(null) }
        for (folder in folders) {
            FilterChip(folder.name, selected = filter == folder.id) { onFilter(folder.id) }
        }
    }
}

/** "Updates paused", with how many changes came since once there are some. */
@Composable
private fun PausedLine(count: Int) {
    val tokens = LocalTokens.current
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.padding(start = 4.dp).size(6.dp).clip(CircleShape).background(tokens.statusWarning))
        Text(
            if (count > 0) fillCopy(ContractCopy.activityPausedNew, "count" to count) else ContractCopy.activityPaused,
            color = tokens.statusWarning,
            fontSize = Metrics.fontLabel,
        )
    }
}
