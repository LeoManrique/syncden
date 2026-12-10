package app.syncden.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderInfo
import app.syncden.contract.SyncStats
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.IconTile
import app.syncden.ui.components.Section
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.status.FolderMark
import app.syncden.ui.status.IssueAction
import app.syncden.ui.status.IssueKind
import app.syncden.ui.status.StatusCardContent
import app.syncden.ui.status.SyncFacts
import app.syncden.ui.status.dimsName
import app.syncden.ui.status.name
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import java.time.Instant

/**
 * What Home shows, derived in the shell from the state it shares with the
 * other pages. [ready] once the configuration and the relay were first
 * read, [loadError] why the configuration never was. [fadedExcept] are the
 * folders the card's issue touches, the others fading; `null` fades none.
 */
data class HomeState(
    val ready: Boolean,
    val loadError: String?,
    val facts: SyncFacts,
    val card: StatusCardContent,
    val factsLine: String,
    val also: List<AlsoItem>,
    val progress: ActionProgress,
    val fadedExcept: List<String>?,
    val summaries: Map<String, SyncStats>,
)

/**
 * The Home tab's root: the status card, then this device's
 * folders as rows that open each folder's page, ending in "Add folder". A
 * damaged configuration shows no folders: the card says why.
 */
@Composable
fun HomeScreen(
    state: HomeState,
    onAction: (IssueAction) -> Unit,
    onPick: (IssueKind) -> Unit,
    onDetails: () -> Unit,
    onOpenFolder: (String) -> Unit,
    onAddFolder: () -> Unit,
) {
    val tokens = LocalTokens.current
    RequestNotificationPermission()
    PageScaffold(title = PhoneCopy.APP_NAME) {
        when {
            state.loadError != null -> Text(state.loadError, color = tokens.statusError, fontSize = Metrics.fontBody)
            !state.ready -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally).padding(top = 32.dp))
            else -> Column(
                modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
                verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing + 4.dp),
            ) {
                StatusCard(state.card, state.factsLine, state.also, state.progress, onAction, onDetails, onPick)
                if (state.facts.damage == null) {
                    FolderSection(state, onOpenFolder, onAddFolder)
                }
            }
        }
    }
}

/** "Folders", then a card of rows ending in "Add folder". */
@Composable
private fun FolderSection(state: HomeState, onOpenFolder: (String) -> Unit, onAddFolder: () -> Unit) {
    val now = rememberTick()
    Section(ContractCopy.foldersTitle) {
        for (folder in state.facts.folders) {
            FolderRow(
                folder = folder,
                mark = state.facts.markOf(folder.id),
                detail = folderDetail(state.summaries[folder.id], now),
                faded = state.fadedExcept?.let { folder.id !in it } ?: false,
                onClick = { onOpenFolder(folder.id) },
            )
            Hairline()
        }
        AddFolderRow(empty = state.facts.folders.isEmpty(), onClick = onAddFolder)
    }
}

/**
 * "245 files · Changed 19m ago", "No files yet" with no file left; `null` until the
 * folder's summary lands, the row keeping the line's height.
 */
private fun folderDetail(summary: SyncStats?, now: Instant): String? {
    if (summary == null) return null
    val count = if (summary.total_files > 0) fileCount(summary.total_files) else ContractCopy.foldersNoFiles
    val changed = summary.last_changed_at?.let { formatTimeAgo(it, now) }?.takeIf { it.isNotEmpty() }
    return if (changed == null) count else "$count · ${fillCopy(ContractCopy.foldersChanged, "time" to changed)}"
}

/** A folder's tile, its name over its files and last change, its state, and the way into its page. */
@Composable
private fun FolderRow(folder: FolderInfo, mark: FolderMark, detail: String?, faded: Boolean, onClick: () -> Unit) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .alpha(if (faded) 0.4f else 1f)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = Metrics.cardPadding, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconTile(AppIcon.Folder)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                folder.name,
                color = if (mark.dimsName) tokens.textSecondary else tokens.textPrimary,
                fontSize = Metrics.fontBody,
                maxLines = 1,
                overflow = TextOverflow.MiddleEllipsis,
            )
            Text(
                detail ?: " ",
                color = tokens.textMuted,
                fontSize = Metrics.fontCaption,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        FolderStateLabel(mark)
        AppIconView(AppIcon.ChevronRight, tint = tokens.textFaint, size = 14.dp)
    }
}

/** The list's last row; the accent while the list is empty, since adding is then the one thing to do. */
@Composable
private fun AddFolderRow(empty: Boolean, onClick: () -> Unit) {
    val tokens = LocalTokens.current
    val color = if (empty) tokens.accentPrimary else tokens.textMuted
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = Metrics.cardPadding, vertical = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(32.dp), contentAlignment = Alignment.Center) {
            AppIconView(AppIcon.Plus, tint = color, size = 14.dp)
        }
        Text(ContractCopy.foldersAddFolder, color = color, fontSize = Metrics.fontBody)
    }
}
