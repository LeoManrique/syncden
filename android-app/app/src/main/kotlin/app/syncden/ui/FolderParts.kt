package app.syncden.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.SyncStats
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.SpinningIcon
import app.syncden.ui.status.FolderMark
import app.syncden.ui.status.icon
import app.syncden.ui.status.kind
import app.syncden.ui.status.words
import app.syncden.ui.status.wordsKind
import app.syncden.ui.theme.Metrics

/** A folder state's small mark and its words; the mark turns while it syncs. */
@Composable
fun FolderStateLabel(mark: FolderMark) {
    val color = badgeColor(mark.kind)
    Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
        if (mark is FolderMark.Syncing) {
            SpinningIcon(mark.icon, color, 11.dp)
        } else {
            AppIconView(mark.icon, tint = color, size = 11.dp)
        }
        Text(mark.words, color = badgeColor(mark.wordsKind), fontSize = Metrics.fontCaption, maxLines = 1)
    }
}

/**
 * "245 files · 268.6 MB", "No files yet" with no file
 * left; `null` until the folder's summary lands.
 */
fun folderSizeLine(summary: SyncStats?): String? =
    when {
        summary == null -> null
        summary.total_files <= 0 -> ContractCopy.foldersNoFiles
        else -> "${fileCount(summary.total_files)} · ${formatSize(summary.total_size)}"
    }
