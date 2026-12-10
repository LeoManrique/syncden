package app.syncden.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderInfo
import app.syncden.contract.FolderMode
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.DialogButton
import app.syncden.ui.components.FieldRow
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.InlineError
import app.syncden.ui.components.LinkRow
import app.syncden.ui.components.Section
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.devices.DeviceRow
import app.syncden.ui.devices.Devices
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.status.name
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * "Only this device so far", or how many devices sync the folder with this
 * one; `null` until the devices are read.
 */
fun syncedWithNote(devices: Devices, folderId: String): String? {
    if (!devices.known) return null
    val others = devices.others(folderId).size
    return if (others == 0) {
        ContractCopy.folderPageDevicesOnlyThis
    } else {
        fillCopy(ContractCopy.folderPageDevicesCount, "count" to others + 1)
    }
}

/**
 * What removing says stays where, by how many other devices sync the folder.
 * Until the devices are read the note is conditional: the relay decides.
 */
fun removeNote(devices: Devices, folderId: String): String {
    if (!devices.known) return ContractCopy.folderPageRemoveNoteUnknown
    return when (val others = devices.others(folderId).size) {
        0 -> ContractCopy.folderPageRemoveNoteLast
        1 -> ContractCopy.folderPageRemoveNoteOne
        else -> fillCopy(ContractCopy.folderPageRemoveNoteMany, "count" to others)
    }
}

/**
 * The Options row to a folder's own rules: "Ignore patterns (3)" while
 * everything but its skip list syncs, "Only *.sav, saves" while only what
 * its include list names does.
 */
fun folderRulesRow(rules: FolderRules): String =
    if (rules.mode == FolderMode.Only) {
        fillCopy(ContractCopy.folderPageOnlySummary, "patterns" to rules.include.joinToString(", "))
    } else {
        PhoneCopy.ignorePatternsRow(rules.ignore.size)
    }

/**
 * A folder's options: its name, edited in a dialog, its id and location; the
 * way to its own rules; the devices it syncs with; and removing it from this
 * device, which asks first. [folder] is `null` once the configuration no
 * longer lists it, while the shell takes the page away.
 */
@Composable
fun FolderOptionsScreen(
    back: Back,
    folder: FolderInfo?,
    devices: Devices,
    names: FolderNameViewModel,
    folders: FolderListViewModel,
    onIgnorePatterns: () -> Unit,
) {
    if (folder == null) {
        PageScaffold(title = "", back = back) {}
        return
    }
    val removal by folders.removal.collectAsStateWithLifecycle()
    val nameState by names.state.collectAsStateWithLifecycle()
    val others = devices.others(folder.id)
    PageScaffold(title = ContractCopy.folderPageTabOptions, back = back) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing + 4.dp),
        ) {
            SurfaceCard {
                FieldRow(ContractCopy.folderPageNameLabel, folder.name, editLabel = ContractCopy.folderPageEdit, onEdit = names::open)
                Hairline()
                FieldRow(ContractCopy.addFolderIdLabel, folder.id, monospace = true)
                Hairline()
                FieldRow(ContractCopy.folderPageLocationLabel, folder.path)
            }
            SurfaceCard {
                LinkRow(
                    icon = null,
                    title = folderRulesRow(folder.rules),
                    detail = if (folder.mode == FolderMode.Only) ContractCopy.folderPageOnlySubtitle else ContractCopy.folderPageIgnoreSubtitle,
                    onClick = onIgnorePatterns,
                )
            }
            Section(ContractCopy.folderPageDevicesTitle, note = syncedWithNote(devices, folder.id)) {
                val self = devices.thisDevice
                if (self == null) {
                    Text(
                        ContractCopy.devicesUnknown,
                        color = LocalTokens.current.textFaint,
                        fontSize = Metrics.fontLabel,
                        modifier = Modifier.padding(Metrics.cardPadding),
                    )
                } else {
                    DeviceRow(self)
                    for (device in others) {
                        Hairline()
                        DeviceRow(device)
                    }
                }
            }
            Section(ContractCopy.folderPageRemoveTitle, note = removeNote(devices, folder.id)) {
                Column(Modifier.padding(Metrics.cardPadding)) {
                    ActionButton(
                        text = ContractCopy.folderPageRemove,
                        onClick = { folders.askRemove(folder) },
                        kind = ButtonKind.Danger,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
    }
    if (nameState.open) {
        NameDialog(folder, nameState, onSave = names::save, onDismiss = names::dismiss)
    }
    removal?.takeIf { it.folder.id == folder.id }?.let { current ->
        RemoveFolderDialog(current, removeNote(devices, folder.id), onConfirm = folders::confirmRemove, onDismiss = folders::cancelRemove)
    }
}

/**
 * Rename [folder]: the field starts at its description, the id showing
 * through while it is empty. Save waits for a change and for the request.
 */
@Composable
private fun NameDialog(folder: FolderInfo, state: FolderNameState, onSave: (String) -> Unit, onDismiss: () -> Unit) {
    val tokens = LocalTokens.current
    var draft by rememberSaveable(folder.id) { mutableStateOf(folder.description) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(ContractCopy.folderPageNameLabel) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = draft,
                    onValueChange = { draft = it },
                    placeholder = { Text(folder.id) },
                    singleLine = true,
                    enabled = !state.saving,
                )
                state.error?.let { InlineError(it) }
            }
        },
        confirmButton = {
            DialogButton(
                ContractCopy.folderPageSave,
                onClick = { onSave(draft) },
                color = tokens.accentPrimary,
                enabled = !state.saving && draft.trim() != folder.description,
            )
        },
        dismissButton = {
            DialogButton(ContractCopy.folderPageCancel, onClick = onDismiss, color = tokens.textSecondary, enabled = !state.saving)
        },
        containerColor = tokens.bgElevated,
    )
}

/**
 * Confirm removing [removal]'s folder, saying what stays where ([note]).
 * Its buttons wait while the request is out, and a failure shows under the
 * question, keeping the dialog open.
 */
@Composable
private fun RemoveFolderDialog(removal: FolderRemoval, note: String, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    val tokens = LocalTokens.current
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(removal.folder.name, maxLines = 1, overflow = TextOverflow.MiddleEllipsis) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(ContractCopy.folderPageRemoveTitle, color = tokens.textPrimary, fontWeight = FontWeight.Medium)
                Text(note, color = tokens.textSecondary)
                removal.error?.let { InlineError(it) }
            }
        },
        confirmButton = {
            DialogButton(
                if (removal.removing) PhoneCopy.REMOVING else ContractCopy.folderPageConfirm,
                onClick = onConfirm,
                color = tokens.statusError,
                enabled = !removal.removing,
            )
        },
        dismissButton = {
            DialogButton(ContractCopy.folderPageCancel, onClick = onDismiss, color = tokens.textSecondary, enabled = !removal.removing)
        },
        containerColor = tokens.bgElevated,
    )
}
