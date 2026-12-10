package app.syncden.ui.addfolder

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderMode
import app.syncden.storage.slugifyFolderId
import app.syncden.ui.FolderRules
import app.syncden.ui.PhoneCopy
import app.syncden.ui.RulesDraft
import app.syncden.ui.RulesEdits
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AreaLabel
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.FieldRow
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.InlineError
import app.syncden.ui.components.RuleFields
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.fillCopy
import app.syncden.ui.patternsIn
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * The last step of adding a folder: the folder picked at [source]'s path, its
 * id, a name and its rules. Joining, the id is fixed and the rules start as
 * the folder's [stored] rules (`null` for a new folder). [add] is the add in
 * hand, shown only when it came from [source]; [onSubmit] starts one.
 */
@Composable
fun AddFolderFormScreen(
    back: Back,
    source: AddSource,
    stored: StoredRules?,
    add: FolderAdd?,
    onSubmit: (id: String, name: String, rules: AddRules) -> Unit,
) {
    val tokens = LocalTokens.current
    val joining = source.joining
    val path = source.path
    var id by rememberSaveable { mutableStateOf(slugifyFolderId(path)) }
    var name by rememberSaveable { mutableStateOf("") }
    // The rules the edits are over: the joined folder's once known, else none.
    val known = (stored as? StoredRules.Known)?.rules
    val base = known ?: FolderRules()
    var edits by rememberSaveable(stateSaver = RulesEdits.Saver) { mutableStateOf(RulesEdits()) }
    // The known rules the edits were made over, `null` while none; saved with
    // the edits so they still follow after process death.
    var editsOver by rememberSaveable(stateSaver = FolderRules.Saver) { mutableStateOf<FolderRules?>(null) }
    // A part with no edit of its own follows a change of the stored rules;
    // lines typed while they were unknown join them once they load.
    LaunchedEffect(known) {
        if (known == null) return@LaunchedEffect
        edits = editsOver?.let { edits.following(it, known) } ?: edits.joiningTyped(known)
        editsOver = known
    }
    val draft = edits.over(base)

    val mine = add?.takeIf { it.source == source }
    val busy = mine != null && (mine.adding || mine.added != null)
    // Another form's add still out holds this one too: one add at a time.
    val canSubmit = !busy && add?.adding != true && (joining ?: id).isNotBlank() && draft.complete
    val title = if (joining != null) fillCopy(ContractCopy.addFolderTitleJoin, "id" to joining) else ContractCopy.addFolderTitle
    PageScaffold(title = title, back = back) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
        ) {
            SurfaceCard {
                FieldRow(ContractCopy.addFolderPathLabel, path)
                if (joining != null) {
                    Hairline()
                    FieldRow(ContractCopy.addFolderIdLabel, joining, monospace = true, note = ContractCopy.addFolderIdHintJoin)
                }
            }
            if (joining == null) {
                OutlinedTextField(
                    value = id,
                    onValueChange = { id = it },
                    label = { Text(ContractCopy.addFolderIdLabel) },
                    placeholder = { Text(ContractCopy.addFolderIdPlaceholder) },
                    supportingText = { Text(ContractCopy.addFolderIdHint) },
                    singleLine = true,
                    enabled = !busy,
                    textStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = Metrics.fontBody),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Ascii, imeAction = ImeAction.Next, autoCorrectEnabled = false),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            OutlinedTextField(
                value = name,
                onValueChange = { name = it },
                label = { Text(ContractCopy.addFolderNameLabel) },
                placeholder = { Text(ContractCopy.addFolderNamePlaceholder) },
                singleLine = true,
                enabled = !busy,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                modifier = Modifier.fillMaxWidth(),
            )
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                AreaLabel(rulesLabel(draft))
                RuleFields(
                    draft,
                    onDraft = { edits = edits.editing(draft, it) },
                    chooseMode = true,
                    enabled = !busy && stored != StoredRules.Loading,
                    notice = { storedNote(stored)?.let { Text(it, color = tokens.textMuted, fontSize = Metrics.fontCaption) } },
                )
            }
            mine?.error?.let { InlineError(it) }
            ActionButton(
                text = if (busy) PhoneCopy.ADDING else ContractCopy.addFolderSubmit,
                onClick = { onSubmit(id, name, addRules(stored, base, draft)) },
                kind = ButtonKind.Primary,
                enabled = canSubmit,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/**
 * What the add does with [draft], the fields' rules over [base]: a joined
 * folder's known [stored] rules are replaced when the user edited them and
 * left alone otherwise; any other draft joins what the folder holds.
 */
fun addRules(stored: StoredRules?, base: FolderRules, draft: RulesDraft): AddRules = when {
    stored is StoredRules.Known && draft.rules != base -> AddRules.Replace(draft)
    stored is StoredRules.Known -> AddRules.AsStored
    else -> AddRules.Join(draft)
}

/** The line under a joined folder's rules while the form does not know them; none for a new folder or known rules. */
fun storedNote(stored: StoredRules?): String? = when (stored) {
    null, is StoredRules.Known -> null
    StoredRules.Loading -> ContractCopy.addFolderRulesLoading
    StoredRules.Unknown -> ContractCopy.addFolderRulesUnknown
}

/**
 * The rules section's label: "Ignore files in this folder (3)" counting the
 * skip list, or "Sync only some files (2)" counting the include list.
 */
fun rulesLabel(draft: RulesDraft): String {
    val only = draft.mode == FolderMode.Only
    val count = patternsIn(if (only) draft.include else draft.ignore).size
    return when {
        count == 0 -> if (only) ContractCopy.addFolderOnlyPatterns else ContractCopy.addFolderPatterns
        only -> fillCopy(ContractCopy.addFolderOnlyPatternsCount, "count" to count)
        else -> fillCopy(ContractCopy.addFolderPatternsCount, "count" to count)
    }
}
