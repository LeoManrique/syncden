package app.syncden.ui.changes

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.FileEventInfo
import app.syncden.contract.FileEventType
import app.syncden.ui.BadgePill
import app.syncden.ui.basename
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.InspectorGroup
import app.syncden.ui.components.InspectorHeader
import app.syncden.ui.components.InspectorSheet
import app.syncden.ui.components.KeyValueRow
import app.syncden.ui.components.inspectorLocation
import app.syncden.ui.devices.Devices
import app.syncden.ui.files.FileRef
import app.syncden.ui.formatDateTime
import app.syncden.ui.formatSize
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * The picked change in a sheet, as the feed recorded it: what happened to
 * which item, when, on which device, and its size then. [folderName] is
 * `null` on a folder's own page. **Show in Files** ([onShowFile], `null` to
 * hide it) is not offered for a directory or a delete.
 */
@Composable
fun ChangeInspectorSheet(
    event: FileEventInfo,
    devices: Devices,
    folderName: String?,
    onShowFile: ((FileRef) -> Unit)?,
    onDismiss: () -> Unit,
) {
    // A change that names no device is this device's own.
    val device = event.from_device?.takeIf { it.isNotEmpty() }?.let(devices::label) ?: ContractCopy.devicesThisDevice
    val kind = activityBadge(event.event_type)
    InspectorSheet(onDismiss) {
        InspectorHeader(
            icon = if (event.is_directory) AppIcon.Folder else AppIcon.File,
            name = basename(event.relative_path),
            location = inspectorLocation(event.relative_path),
        )
        BadgePill(kind)
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            KeyValueRow(ContractCopy.changeWhen, formatDateTime(event.created_at) ?: event.created_at)
            KeyValueRow(ContractCopy.changeDevice, device)
            folderName?.let { KeyValueRow(ContractCopy.changeFolder, it) }
            // A delete records no size, and a directory has none of its own.
            if (!event.is_directory && event.event_type != FileEventType.Deleted) {
                KeyValueRow(ContractCopy.filesSize, formatSize(event.file_size))
            }
        }
        val old = event.old_path
        if (event.event_type == FileEventType.Renamed && !old.isNullOrEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                RenamePath(ContractCopy.changeRenamedFrom, old)
                RenamePath(ContractCopy.changeRenamedTo, event.relative_path)
            }
        }
        if (onShowFile != null && !event.is_directory && event.event_type != FileEventType.Deleted) {
            ActionButton(
                ContractCopy.changeShowInFiles,
                onClick = { onShowFile(FileRef(event.sync_folder, event.relative_path)) },
                modifier = Modifier.fillMaxWidth(),
                icon = AppIcon.File,
            )
        }
    }
}

/**
 * One end of a rename, its whole [path] from the folder's top under its
 * [title]: wrapped, never cut, so the two read one over the other.
 */
@Composable
private fun RenamePath(title: String, path: String) {
    InspectorGroup(title) {
        SelectionContainer {
            Text(path, color = LocalTokens.current.textSecondary, fontSize = Metrics.fontLabel)
        }
    }
}
