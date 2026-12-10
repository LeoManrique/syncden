package app.syncden.ui.addfolder

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import app.syncden.contract.ContractCopy
import app.syncden.storage.SharedStorage
import app.syncden.ui.PhoneCopy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.DialogButton
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.InlineError
import app.syncden.ui.components.LinkRow
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * Choose where a folder lives on this phone: [folderId] when joining one the
 * account already syncs, `null` for a new one. "Use this folder" hands the
 * folder shown to [onUse]; Back goes up a level before it leaves.
 */
@Composable
fun FolderPickerScreen(folderId: String?, back: Back, onUse: (path: String) -> Unit) {
    val tokens = LocalTokens.current
    val context = LocalContext.current
    val storage = remember { SharedStorage.primary(context) }
    if (storage == null) {
        PageScaffold(title = PhoneCopy.CHOOSE_FOLDER, back = back) {
            InlineError(PhoneCopy.STORAGE_UNAVAILABLE)
        }
        return
    }
    val model: FolderPickerViewModel = viewModel(factory = FolderPickerViewModel.factory(storage))
    val state by model.state.collectAsStateWithLifecycle()

    BackHandler(enabled = !state.isRoot) { model.up() }

    PageScaffold(title = PhoneCopy.CHOOSE_FOLDER, back = back) {
        Column(
            modifier = Modifier.weight(1f).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    if (folderId != null) ContractCopy.addFolderSubtitleJoin else PhoneCopy.CHOOSE_NEW_FOLDER,
                    color = tokens.textSecondary,
                    fontSize = Metrics.fontLabel,
                )
                Text(
                    location(storage, state),
                    color = tokens.textMuted,
                    fontSize = Metrics.fontCaption,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 2,
                    overflow = TextOverflow.MiddleEllipsis,
                )
            }
            Box(Modifier.weight(1f)) {
                FolderEntries(state, onOpen = model::open)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ActionButton(
                    text = PhoneCopy.CREATE_FOLDER,
                    onClick = model::showNewFolder,
                    icon = AppIcon.Plus,
                    modifier = Modifier.weight(1f),
                )
                ActionButton(
                    text = PhoneCopy.USE_FOLDER,
                    // The root holds Android's own folders, and a folder there would contain every other one.
                    onClick = { onUse(state.dir.absolutePath) },
                    kind = ButtonKind.Primary,
                    enabled = !state.isRoot,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }

    if (state.newFolderOpen) {
        NewFolderDialog(
            // Checks against the listing this composition shows, so a listing
            // that arrives while the dialog is open re-checks the name.
            problemOf = { name -> model.newFolderProblem(state, name) },
            submitProblem = state.newFolderProblem,
            onNameChanged = model::newFolderNameChanged,
            onCreate = model::createFolder,
            onDismiss = model::dismissNewFolder,
        )
    }
}

/** Where the picker is, as "Phone storage" and the path below it. */
private fun location(storage: SharedStorage, state: FolderPickerState): String =
    if (state.isRoot) {
        PhoneCopy.PHONE_STORAGE
    } else {
        PhoneCopy.PHONE_STORAGE + "/" + state.dir.relativeTo(storage.root).path
    }

/** The folders inside the one shown, in a card that scrolls; or why there are none. */
@Composable
private fun BoxScope.FolderEntries(state: FolderPickerState, onOpen: (java.io.File) -> Unit) {
    val tokens = LocalTokens.current
    val folders = state.folders
    when {
        state.loading -> CircularProgressIndicator(Modifier.size(24.dp).align(Alignment.TopCenter), color = tokens.textMuted, strokeWidth = 2.dp)
        folders == null -> InlineError(PhoneCopy.FOLDER_UNREADABLE)
        folders.isEmpty() -> Text(PhoneCopy.NO_SUBFOLDERS, color = tokens.textMuted, fontSize = Metrics.fontLabel)
        else -> SurfaceCard {
            LazyColumn {
                itemsIndexed(folders, key = { _, folder -> folder.name }) { index, folder ->
                    if (index > 0) Hairline()
                    LinkRow(icon = AppIcon.Folder, title = folder.name, detail = null, onClick = { onOpen(folder) })
                }
            }
        }
    }
}

/**
 * Name a folder to create. [problemOf] checks each keystroke; [submitProblem]
 * is why the last attempt failed on disk, until the name is edited.
 */
@Composable
private fun NewFolderDialog(
    problemOf: (String) -> String?,
    submitProblem: String?,
    onNameChanged: () -> Unit,
    onCreate: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = LocalTokens.current
    var name by rememberSaveable { mutableStateOf("") }
    val problem = if (name.isEmpty()) null else problemOf(name)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(PhoneCopy.CREATE_FOLDER) },
        text = {
            OutlinedTextField(
                value = name,
                onValueChange = {
                    name = it
                    onNameChanged()
                },
                label = { Text(PhoneCopy.FOLDER_NAME) },
                singleLine = true,
                isError = (problem ?: submitProblem) != null,
                supportingText = (problem ?: submitProblem)?.let { message -> { Text(message) } },
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = {
            DialogButton(PhoneCopy.CREATE, onClick = { onCreate(name) }, color = tokens.accentPrimary, enabled = name.isNotEmpty() && problem == null)
        },
        dismissButton = {
            DialogButton(ContractCopy.addFolderCancel, onClick = onDismiss, color = tokens.textSecondary)
        },
        containerColor = tokens.bgElevated,
    )
}
