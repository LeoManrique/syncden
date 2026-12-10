package app.syncden.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderMode
import app.syncden.ui.FolderRules
import app.syncden.ui.RulesDraft
import app.syncden.ui.RulesEdits
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * The pattern editor: saved rules as text areas, one pattern per line, with
 * Save and Revert under them; the rules are saved whole. A part of [edits]
 * with none shows the saved [rules]. With [chooseMode] the mode is chosen at
 * the top. Nothing responds while [enabled] is false.
 */
@Composable
fun PatternEditor(
    rules: FolderRules,
    edits: RulesEdits,
    onEdits: (RulesEdits) -> Unit,
    onSave: () -> Unit,
    chooseMode: Boolean,
    error: String? = null,
    enabled: Boolean = true,
) {
    val shown = edits.over(rules)
    val dirty = shown.rules != rules
    RuleFields(
        shown,
        onDraft = { onEdits(edits.editing(shown, it)) },
        chooseMode = chooseMode,
        error = error,
        enabled = enabled,
    ) {
        if (dirty) {
            ActionButton(text = ContractCopy.foldersPatternRevert, onClick = { onEdits(RulesEdits()) }, kind = ButtonKind.Ghost, enabled = enabled)
        }
        ActionButton(
            text = ContractCopy.foldersPatternSave,
            onClick = onSave,
            kind = ButtonKind.Primary,
            enabled = dirty && shown.complete && enabled,
        )
    }
}

/**
 * A draft's fields: with [chooseMode], Exclude or Include at the top.
 * Exclude shows the skip list's area alone; Include shows the include area
 * over the skip area. [error] and [notice] sit under the skip area, then the
 * "?" help button and [actions].
 */
@Composable
fun RuleFields(
    draft: RulesDraft,
    onDraft: (RulesDraft) -> Unit,
    chooseMode: Boolean,
    error: String? = null,
    enabled: Boolean = true,
    notice: @Composable () -> Unit = {},
    actions: @Composable RowScope.() -> Unit = {},
) {
    val only = draft.mode == FolderMode.Only
    Column(verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing)) {
        if (chooseMode) {
            SegmentedChoice(
                options = listOf(FolderMode.Except to ContractCopy.foldersModeExcept, FolderMode.Only to ContractCopy.foldersModeOnly),
                selected = draft.mode,
                onSelect = { onDraft(draft.copy(mode = it)) },
                enabled = enabled,
            )
        }
        if (only) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                AreaLabel(ContractCopy.foldersIncludeLabel)
                PatternTextArea(
                    text = draft.include,
                    onText = { onDraft(draft.copy(include = it)) },
                    enabled = enabled,
                    placeholder = ContractCopy.foldersIncludePlaceholder,
                    description = ContractCopy.foldersIncludeLabel,
                )
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (only) AreaLabel(ContractCopy.foldersExceptLabel)
            PatternTextArea(
                text = draft.ignore,
                onText = { onDraft(draft.copy(ignore = it)) },
                enabled = enabled,
                description = if (only) ContractCopy.foldersExceptLabel else ContractCopy.settingsIgnoreTitle,
            )
            error?.let { InlineError(it) }
        }
        notice()
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PatternHelpButton(draft.mode)
            Spacer(Modifier.weight(1f))
            actions()
        }
    }
}

/**
 * The "?" beside the rules: a dialog saying how the lists on screen work,
 * with a whole example list and what it does, Include's words in Include,
 * Exclude's otherwise.
 */
@Composable
private fun PatternHelpButton(mode: FolderMode) {
    val tokens = LocalTokens.current
    var shown by rememberSaveable { mutableStateOf(false) }
    IconButton(onClick = { shown = true }) {
        AppIconView(AppIcon.Help, tokens.textMuted, contentDescription = ContractCopy.foldersHelp)
    }
    if (shown) {
        AlertDialog(
            onDismissRequest = { shown = false },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        if (mode == FolderMode.Only) ContractCopy.foldersHelpOnly else ContractCopy.foldersHelpExcept,
                        color = tokens.textPrimary,
                    )
                    HelpExample(mode)
                    Text(
                        if (mode == FolderMode.Only) ContractCopy.foldersHelpOnlyMeaning else ContractCopy.foldersHelpExceptMeaning,
                        color = tokens.textPrimary,
                    )
                    Text(ContractCopy.foldersHelpShared, color = tokens.textMuted)
                }
            },
            confirmButton = {
                DialogButton(ContractCopy.foldersHelpClose, onClick = { shown = false }, color = tokens.accentPrimary)
            },
            containerColor = tokens.bgElevated,
        )
    }
}

/** The help's example as the areas would hold it: in Include each list under its label, otherwise the one list. */
@Composable
private fun HelpExample(mode: FolderMode) {
    val tokens = LocalTokens.current
    val shape = RoundedCornerShape(Metrics.radiusControl)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.bgPrimary)
            .border(1.dp, tokens.surfaceBorderStrong, shape)
            .padding(8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (mode == FolderMode.Only) {
            HelpExampleList(ContractCopy.foldersHelpOnlyExampleInclude, ContractCopy.foldersIncludeLabel)
            HelpExampleList(ContractCopy.foldersHelpOnlyExampleExcept, ContractCopy.foldersExceptLabel)
        } else {
            HelpExampleList(ContractCopy.foldersHelpExceptExample)
        }
    }
}

@Composable
private fun HelpExampleList(lines: String, label: String? = null) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        if (label != null) {
            Text(label, color = LocalTokens.current.textMuted, fontSize = Metrics.fontLabel, fontWeight = FontWeight.Medium)
        }
        Text(lines, color = LocalTokens.current.textPrimary, fontFamily = FontFamily.Monospace, fontSize = Metrics.fontBody)
    }
}

/**
 * The monospace text area itself, one pattern per line, with its
 * [placeholder] while empty; [description] is what a screen reader calls it.
 */
@Composable
fun PatternTextArea(
    text: String,
    onText: (String) -> Unit,
    enabled: Boolean = true,
    placeholder: String = ContractCopy.foldersPatternPlaceholder,
    description: String = ContractCopy.settingsIgnoreTitle,
) {
    OutlinedTextField(
        value = text,
        onValueChange = onText,
        placeholder = { Text(placeholder) },
        minLines = 5,
        enabled = enabled,
        textStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = Metrics.fontBody),
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(max = 320.dp)
            .semantics { contentDescription = description },
    )
}

/** A small caption over an area, or over a group of them. */
@Composable
fun AreaLabel(text: String) {
    Text(
        text,
        color = LocalTokens.current.textMuted,
        fontSize = Metrics.fontLabel,
        fontWeight = FontWeight.Medium,
        modifier = Modifier.padding(start = 4.dp),
    )
}
