package app.syncden.ui.files

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.syncden.contract.ContractCopy
import app.syncden.contract.FileStatus
import app.syncden.contract.FolderInfo
import app.syncden.contract.TrackedFile
import app.syncden.ui.BadgeKind
import app.syncden.ui.BadgePill
import app.syncden.ui.EmptyCard
import app.syncden.ui.LoadFailed
import app.syncden.ui.StatusBadge
import app.syncden.ui.basename
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.CardSlice
import app.syncden.ui.components.FilterChip
import app.syncden.ui.components.FilterChipRow
import app.syncden.ui.components.SearchField
import app.syncden.ui.components.folderLocation
import app.syncden.ui.components.folds
import app.syncden.ui.components.picks
import app.syncden.ui.devices.Devices
import app.syncden.ui.dirname
import app.syncden.ui.fileCount
import app.syncden.ui.fillCopy
import app.syncden.ui.formatSize
import app.syncden.ui.formatTimeAgo
import app.syncden.ui.rememberTick
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.status.name
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import java.time.Instant

/**
 * The Files tab: every file the folders sync, one group per folder in config
 * order, with a search and filter chips that show the matches as a flat list.
 * [pick] is the file whose details show in a sheet; [onDeleted] hears of each
 * accepted delete. The page waits for its own read and [foldersLoaded].
 */
@Composable
fun FilesScreen(
    model: FilesViewModel,
    folders: List<FolderInfo>,
    foldersLoaded: Boolean,
    devices: Devices,
    maxFileSize: Long?,
    pick: FileRef?,
    onPick: (FileRef?) -> Unit,
    onDeleted: (FileRef) -> Unit,
    onShowFolder: (String) -> Unit,
) {
    val tokens = LocalTokens.current
    val state by model.state.collectAsStateWithLifecycle()
    LifecycleStartEffect(model) {
        model.watch()
        onStopOrDispose { model.unwatch() }
    }
    var query by rememberSaveable { mutableStateOf("") }
    var filter by rememberSaveable { mutableStateOf(FileFilter.All) }
    val loaded = state.loaded && foldersLoaded

    // Every group starts open, its directories closed.
    val folderIds = folders.map { it.id }
    LaunchedEffect(loaded, folderIds) {
        if (loaded) model.openGroups(folderIds)
    }
    // A pick, made here or by another page, opens what holds it.
    LaunchedEffect(pick) {
        pick?.let(model::reveal)
    }

    val names = remember(folders) { folders.associate { it.id to it.name } }
    val locate = { ref: FileRef -> folderLocation(names[ref.folderId] ?: ref.folderId, dirname(ref.path)) }
    val index = state.index
    val needle = query.trim().lowercase()

    PageScaffold(title = ContractCopy.shellPageFiles) {
        Text(ContractCopy.filesSubtitleAll, color = tokens.textMuted, fontSize = Metrics.fontLabel)
        SearchField(query, onValueChange = { query = it }, placeholder = ContractCopy.filesSearchAll)
        FilterChipRow {
            for (option in FileFilter.entries) {
                FilterChip(option.title, selected = filter == option, count = index.count(option)) { filter = option }
            }
        }
        when {
            state.failed -> LoadFailed(ContractCopy.filesLoadFailed, onRetry = model::retry)
            !loaded -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally).padding(top = 24.dp))
            folders.isEmpty() -> EmptyCard(AppIcon.File, ContractCopy.filesEmptyTitle)
            filter == FileFilter.All && needle.isEmpty() ->
                FileTree(index, folders, state.expanded, model, pick, onPick, onShowFolder)
            else -> FileList(index, filter, needle, locate, pick, onPick)
        }
    }

    if (loaded) {
        pick?.let { ref ->
            val details = FileDetails(
                ref = ref,
                file = index.file(ref),
                remote = state.remote[ref],
                location = locate(ref),
                maxFileSize = maxFileSize,
                devices = devices.deviceCount(ref.folderId),
                deleting = ref in state.deleting,
                deleteError = state.deleteErrors[ref],
            )
            FileInspectorSheet(
                details,
                // The file itself leaves on the core's push.
                onDelete = { model.delete(ref) { onDeleted(ref) } },
                onCancelDelete = { model.dismissDeleteError(ref) },
                onDismiss = { onPick(null) },
            )
        }
    }
}

/**
 * The groups and what is open in them ([expanded], kept by [model]), each
 * group a card of its own: the file count with Expand All and Collapse All
 * over them.
 */
@Composable
private fun ColumnScope.FileTree(
    index: FileIndex,
    folders: List<FolderInfo>,
    expanded: Set<String>,
    model: FilesViewModel,
    pick: FileRef?,
    onPick: (FileRef) -> Unit,
    onShowFolder: (String) -> Unit,
) {
    val tokens = LocalTokens.current
    val now = rememberTick()
    val groups = remember(index, folders) { index.groups(folders) }
    val rows = remember(groups, expanded) { visibleRows(groups, expanded) }
    val folderKeys = remember(groups) { allFolderKeys(groups) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            fileCount(index.leaves.size.toLong()),
            color = tokens.textMuted,
            fontSize = Metrics.fontLabel,
            modifier = Modifier.weight(1f).padding(start = 4.dp),
        )
        ActionButton(ContractCopy.filesExpandAll, onClick = { model.setExpanded(folderKeys) }, kind = ButtonKind.Ghost)
        ActionButton(ContractCopy.filesCollapseAll, onClick = { model.setExpanded(emptySet()) }, kind = ButtonKind.Ghost)
    }
    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = Metrics.pagePadding)) {
        itemsIndexed(rows, key = { _, row -> row.node.key }) { position, row ->
            val node = row.node
            val heads = row.level == 0
            val ends = position == rows.lastIndex || rows[position + 1].level == 0
            Column {
                // A hairline only under an open group's header.
                CardSlice(first = heads, last = ends, hairline = heads && !ends) {
                    val file = node.file
                    when {
                        heads -> GroupRow(node, node.key in expanded, index, onToggle = { model.toggle(node.key) }, onShowFolder)
                        node.isFolder -> DirectoryRow(node, row.level, node.key in expanded, onToggle = { model.toggle(node.key) })
                        file != null -> FileTreeRow(file, row.level, now, selected = pick == FileRef.of(file)) { onPick(FileRef.of(file)) }
                    }
                }
                if (ends) Spacer(Modifier.height(Metrics.stackSpacing))
            }
        }
    }
}

/**
 * A folder's group header: its disclosure, glyph and name, "No files yet"
 * for a folder with none, its Pending and Errors counts when they are not
 * zero, and **Folder details** beside the part that folds.
 */
@Composable
private fun GroupRow(group: TreeNode, open: Boolean, index: FileIndex, onToggle: () -> Unit, onShowFolder: (String) -> Unit) {
    val tokens = LocalTokens.current
    val empty = group.children.isEmpty()
    val pending = index.count(FileFilter.Pending, group.syncFolder)
    val errors = index.count(FileFilter.Errors, group.syncFolder)
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Row(
            modifier = Modifier
                .weight(1f)
                .folds(open, onToggle)
                .padding(start = Metrics.cardPadding, top = 12.dp, bottom = 12.dp, end = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Disclosure(open, shown = !empty)
            FolderGlyph(open)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    group.name,
                    color = tokens.textPrimary,
                    fontSize = Metrics.fontBody,
                    fontWeight = FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.MiddleEllipsis,
                )
                if (empty || pending > 0 || errors > 0) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (empty) Text(ContractCopy.foldersNoFiles, color = tokens.textMuted, fontSize = Metrics.fontCaption)
                        if (pending > 0) BadgePill(StatusBadge(fillCopy(ContractCopy.filesGroupPending, "count" to pending), BadgeKind.Warning))
                        if (errors > 0) BadgePill(StatusBadge(fillCopy(ContractCopy.filesGroupErrors, "count" to errors), BadgeKind.Error))
                    }
                }
            }
        }
        Text(
            ContractCopy.filesFolderDetails,
            color = tokens.accentPrimary,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
            modifier = Modifier
                .minimumInteractiveComponentSize()
                .clickable(role = Role.Button) { onShowFolder(group.syncFolder) }
                .padding(horizontal = 12.dp, vertical = 12.dp),
        )
    }
}

/** A directory inside a group: its disclosure, glyph and name, stepped in by its [level]. */
@Composable
private fun DirectoryRow(node: TreeNode, level: Int, open: Boolean, onToggle: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .folds(open, onToggle)
            .padding(start = indent(level), end = Metrics.cardPadding, top = 10.dp, bottom = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Disclosure(open, shown = node.children.isNotEmpty())
        FolderGlyph(open)
        Text(
            node.name,
            color = LocalTokens.current.textPrimary,
            fontSize = Metrics.fontLabel,
            maxLines = 1,
            overflow = TextOverflow.MiddleEllipsis,
        )
    }
}

/** A file in the tree: its name over its size and when it last changed, and its status. */
@Composable
private fun FileTreeRow(file: TrackedFile, level: Int, now: Instant, selected: Boolean, onSelect: () -> Unit) {
    val tokens = LocalTokens.current
    val changed = formatTimeAgo(file.last_modified, now)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .picks(selected, tokens.accentSubtle, onSelect)
            .padding(start = indent(level), end = Metrics.cardPadding, top = 8.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        // The disclosure's room, so a file's name lines up with its sibling folders'.
        Spacer(Modifier.width(DISCLOSURE))
        AppIconView(AppIcon.File, tint = tokens.textMuted, size = GLYPH)
        FileWords(basename(file.relative_path), listOf(formatSize(file.file_size), changed).filter { it.isNotEmpty() }.joinToString(" · "))
        FileStatusMark(file)
    }
}

/**
 * The search's or a filter's matches, across every folder, in the index's
 * order; the filter's own words when nothing matches and no search narrows
 * it.
 */
@Composable
private fun ColumnScope.FileList(
    index: FileIndex,
    filter: FileFilter,
    needle: String,
    locate: (FileRef) -> String,
    pick: FileRef?,
    onPick: (FileRef) -> Unit,
) {
    val matches = remember(index, filter, needle) {
        index.leaves.filter { filter.matches(it.status) && (needle.isEmpty() || it.relative_path.lowercase().contains(needle)) }
    }
    if (matches.isEmpty()) {
        EmptyCard(
            AppIcon.Search,
            title = if (needle.isEmpty() && filter == FileFilter.Errors) ContractCopy.filesNoErrorsAll else ContractCopy.filesNoMatch,
            body = ContractCopy.filesNoPending.takeIf { needle.isEmpty() && filter == FileFilter.Pending },
        )
        return
    }
    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = Metrics.pagePadding)) {
        // The row's id is the ledger's own, unique across every folder.
        itemsIndexed(matches, key = { _, file -> file.id.toLong() }) { position, file ->
            val ref = FileRef.of(file)
            CardSlice(first = position == 0, last = position == matches.lastIndex) {
                FileListRow(file, locate(ref), selected = pick == ref) { onPick(ref) }
            }
        }
    }
}

/** A file in the list: its name over where it sits, and its status. */
@Composable
private fun FileListRow(file: TrackedFile, location: String, selected: Boolean, onSelect: () -> Unit) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .picks(selected, tokens.accentSubtle, onSelect)
            .padding(horizontal = Metrics.cardPadding, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AppIconView(AppIcon.File, tint = tokens.textMuted, size = GLYPH)
        FileWords(basename(file.relative_path), location)
        FileStatusMark(file)
    }
}

/** A file row's name over its detail line, taking the row's free width. */
@Composable
private fun RowScope.FileWords(name: String, detail: String) {
    val tokens = LocalTokens.current
    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(name, color = tokens.textPrimary, fontSize = Metrics.fontLabel, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
        if (detail.isNotEmpty()) {
            Text(detail, color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
        }
    }
}

/** A file's status: a quiet tick when synced, its pill otherwise. */
@Composable
private fun FileStatusMark(file: TrackedFile) {
    val tokens = LocalTokens.current
    if (file.status == FileStatus.Synced) {
        AppIconView(AppIcon.Check, tint = tokens.statusSuccess, size = 12.dp, contentDescription = ContractCopy.fileStatusSynced)
    } else {
        BadgePill(fileBadge(file.status, file.fail_reason))
    }
}

/** A folder's chevron, turned down while it is open; kept as room when it has nothing to show. */
@Composable
private fun Disclosure(open: Boolean, shown: Boolean) {
    val turn by animateFloatAsState(if (open) 90f else 0f, label = "disclosure")
    AppIconView(
        AppIcon.ChevronRight,
        tint = LocalTokens.current.textFaint,
        size = DISCLOSURE,
        modifier = Modifier.graphicsLayer {
            rotationZ = turn
            alpha = if (shown) 1f else 0f
        },
    )
}

@Composable
private fun FolderGlyph(open: Boolean) {
    AppIconView(if (open) AppIcon.FolderOpen else AppIcon.FolderClosed, tint = LocalTokens.current.statusWarning, size = GLYPH)
}

/** Where a row at [level] starts: the card's padding, then a step per level under its group. */
private fun indent(level: Int) = Metrics.cardPadding + TREE_STEP * level

/** How far each level of the tree steps in. */
private val TREE_STEP = 14.dp

/** A folder's chevron, and the room a file's row keeps for it. */
private val DISCLOSURE = 12.dp

/** A row's folder or file glyph. */
private val GLYPH = 16.dp
