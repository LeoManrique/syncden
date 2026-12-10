package app.syncden.ui.files

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.FileStatus
import app.syncden.contract.RemoteFileStateInfo
import app.syncden.contract.TrackedFile
import app.syncden.ui.BadgePill
import app.syncden.ui.EmptyCard
import app.syncden.ui.basename
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.IndeterminateBar
import app.syncden.ui.components.InlineError
import app.syncden.ui.components.InspectorGroup
import app.syncden.ui.components.InspectorHeader
import app.syncden.ui.components.InspectorSheet
import app.syncden.ui.components.KeyValueRow
import app.syncden.ui.failReasonLabel
import app.syncden.ui.formatDateTime
import app.syncden.ui.formatSize
import app.syncden.ui.formatTimeAgo
import app.syncden.ui.isTooLarge
import app.syncden.ui.rememberTick
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/** What the details sheet shows of the picked file, read from the Files tab's state. */
class FileDetails(
    val ref: FileRef,
    /** The local index's row; `null` once the file left it. */
    val file: TrackedFile?,
    /** What this device last sent or received of it; `null` while it was never confirmed on the relay. */
    val remote: RemoteFileStateInfo?,
    /** Where it sits: "folder › directory". */
    val location: String,
    /** The plan's per-file limit, while the relay has published one. */
    val maxFileSize: Long?,
    /** How many devices sync its folder, for the delete's question. */
    val devices: Int?,
    val deleting: Boolean,
    val deleteError: String?,
)

/**
 * The picked file in a sheet: this device's copy, what this device last sent
 * or received of it, and **Delete on every device** once the file has a
 * relay-side record, off while a delete is pending or out. The delete asks
 * first, in the sheet.
 */
@Composable
fun FileInspectorSheet(details: FileDetails, onDelete: () -> Unit, onCancelDelete: () -> Unit, onDismiss: () -> Unit) {
    InspectorSheet(onDismiss) {
        val file = details.file
        if (file == null) {
            EmptyCard(AppIcon.File, ContractCopy.filesNotFoundTitle, ContractCopy.filesNotFoundBody)
        } else {
            FileFacts(details, file)
            DeleteAction(details, file, onDelete, onCancelDelete)
        }
    }
}

@Composable
private fun FileFacts(details: FileDetails, file: TrackedFile) {
    val tokens = LocalTokens.current
    val now = rememberTick()
    val badge = fileBadge(file.status, file.fail_reason)
    InspectorHeader(AppIcon.File, basename(details.ref.path), details.location)
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
        BadgePill(badge)
        // The core reports a status per transfer, not bytes moved, so a moving file gets a bar without a percentage.
        if (file.status == FileStatus.Uploading || file.status == FileStatus.Downloading) {
            IndeterminateBar(Modifier.width(120.dp))
        }
    }
    if (FileFilter.Errors.matches(file.status)) Failure(file, details.maxFileSize)
    InspectorGroup(ContractCopy.filesOnThisDevice) {
        KeyValueRow(ContractCopy.filesSize, formatSize(file.file_size))
        KeyValueRow(ContractCopy.filesModified, formatDateTime(file.last_modified) ?: file.last_modified)
    }
    InspectorGroup(ContractCopy.filesOnTheRelay) {
        val remote = details.remote
        if (remote != null && remote.remote_hash.isNotEmpty()) {
            KeyValueRow(ContractCopy.filesContentHash, remote.remote_hash.take(HASH_PREFIX))
            formatTimeAgo(remote.synced_at, now).takeIf { it.isNotEmpty() }?.let { KeyValueRow(ContractCopy.filesLastSynced, it) }
        } else {
            Text(ContractCopy.filesNotOnRelay, color = tokens.textMuted, fontSize = Metrics.fontLabel)
        }
    }
}

/**
 * Why the file isn't synced: its reason when the core recorded one, with the
 * raw error under it for a closer look. A too-large file waits rather than
 * fails, so its box reads as a warning.
 */
@Composable
private fun Failure(file: TrackedFile, maxFileSize: Long?) {
    val tokens = LocalTokens.current
    val tooLarge = isTooLarge(file.status, file.fail_reason)
    val reason = file.fail_reason
    TintedBox(if (tooLarge) tokens.statusWarningBg else tokens.statusErrorBg, spacing = 4.dp) {
        Text(
            reason?.let { failReasonLabel(it, maxFileSize) } ?: ContractCopy.filesFailedTitle,
            color = if (tooLarge) tokens.statusWarning else tokens.statusError,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
        )
        Text(
            if (tooLarge) ContractCopy.filesTooLargeBody else ContractCopy.filesFailedBody,
            color = tokens.textSecondary,
            fontSize = Metrics.fontCaption,
        )
        val detail = file.fail_detail
        if (reason != null && !detail.isNullOrEmpty()) {
            SelectionContainer {
                Text(detail, color = tokens.textMuted, fontSize = Metrics.fontCaption, fontFamily = FontFamily.Monospace)
            }
        }
    }
}

/** Delete on every device, then its question in place of it until Confirm or Cancel. */
@Composable
private fun DeleteAction(details: FileDetails, file: TrackedFile, onDelete: () -> Unit, onCancelDelete: () -> Unit) {
    val remote = details.remote ?: return
    if (remote.remote_hash.isEmpty()) return
    val tokens = LocalTokens.current
    val busy = details.deleting || remote.status == FileStatus.PendingDelete || file.status == FileStatus.PendingDelete
    var confirming by rememberSaveable(details.ref) { mutableStateOf(false) }
    if (!confirming) {
        ActionButton(
            ContractCopy.filesDelete,
            onClick = { confirming = true },
            modifier = Modifier.fillMaxWidth(),
            kind = ButtonKind.Danger,
            icon = AppIcon.Trash,
            enabled = !busy,
        )
        return
    }
    TintedBox(tokens.statusErrorBg, spacing = 10.dp) {
        Text(
            deleteQuestion(basename(details.ref.path), details.devices),
            color = tokens.textPrimary,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
        )
        details.deleteError?.let { InlineError(it) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ActionButton(ContractCopy.folderPageConfirm, onClick = onDelete, kind = ButtonKind.Danger, enabled = !busy)
            ActionButton(
                ContractCopy.folderPageCancel,
                onClick = {
                    confirming = false
                    onCancelDelete()
                },
                kind = ButtonKind.Ghost,
            )
        }
    }
}

/** A full-width box on [background], its [content] stacked [spacing] apart: the failure's and the delete question's. */
@Composable
private fun TintedBox(background: Color, spacing: Dp, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(Metrics.radiusControl))
            .background(background)
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

/** How much of the content hash the details show. */
private const val HASH_PREFIX = 8
