package app.syncden.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.syncden.contract.ContractCopy
import app.syncden.contract.FolderMode
import app.syncden.ui.components.PatternEditor
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * What a rules page says about itself: its [title] and [subtitle], those
 * while the draft is in "Sync only" mode ([onlyTitle] and [onlySubtitle], a
 * folder's page), and a [note] under the editor with an optional link
 * ([noteLink] and [onNoteLink]).
 */
class IgnoreListWords(
    val title: String,
    val subtitle: String,
    val onlyTitle: String = title,
    val onlySubtitle: String = subtitle,
    val note: String? = null,
    val noteLink: String? = null,
    val onNoteLink: (() -> Unit)? = null,
)

/** "Plus 3 patterns for all folders.", under a folder's own list. */
fun globalPatternsNote(count: Int): String =
    when (count) {
        0 -> ContractCopy.folderPageGlobalPatternsNone
        1 -> ContractCopy.folderPageGlobalPatternsOne
        else -> fillCopy(ContractCopy.folderPageGlobalPatterns, "count" to count)
    }

/**
 * One rules editor, a folder's own or every folder's list: the lists as text
 * areas, saved whole, with the mode chosen too when [chooseMode]. The editor
 * shows a save once the configuration changes and waits while one is out.
 */
@Composable
fun IgnorePatternsScreen(
    back: Back,
    rules: FolderRules,
    chooseMode: Boolean,
    words: IgnoreListWords,
    model: IgnorePatternsViewModel,
) {
    val tokens = LocalTokens.current
    val state by model.state.collectAsStateWithLifecycle()
    var edits by rememberSaveable(stateSaver = RulesEdits.Saver) { mutableStateOf(RulesEdits()) }
    // The edits drop once the core took them and the editor shows the rules it
    // then held. Each save is acted on once; later edits end it without a drop.
    LaunchedEffect(state.saved, rules) {
        val saved = state.saved ?: return@LaunchedEffect
        when {
            saved.edits != edits -> model.consumeSaved(saved.seq)
            rules == saved.after -> {
                edits = RulesEdits()
                model.consumeSaved(saved.seq)
            }
            rules != saved.before -> model.consumeSaved(saved.seq)
        }
    }
    // A part with no edit of its own follows a change from another device.
    var shown by remember { mutableStateOf(rules) }
    LaunchedEffect(rules) {
        edits = edits.following(shown, rules)
        shown = rules
    }
    val only = (edits.mode ?: rules.mode) == FolderMode.Only
    PageScaffold(title = if (only) words.onlyTitle else words.title, back = back) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
        ) {
            Text(if (only) words.onlySubtitle else words.subtitle, color = tokens.textMuted, fontSize = Metrics.fontLabel)
            PatternEditor(
                rules = rules,
                edits = edits,
                onEdits = { edits = it },
                onSave = { model.save(edits, rules) },
                chooseMode = chooseMode,
                error = state.error,
                enabled = !state.busy,
            )
            words.note?.let { note -> NoteLine(note, words.noteLink, words.onNoteLink) }
        }
    }
}

@Composable
private fun NoteLine(note: String, link: String?, onLink: (() -> Unit)?) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier.padding(horizontal = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(note, color = tokens.textMuted, fontSize = Metrics.fontCaption, modifier = Modifier.weight(1f, fill = false))
        if (link != null && onLink != null) {
            Text(
                link,
                color = tokens.accentPrimary,
                fontSize = Metrics.fontCaption,
                modifier = Modifier
                    .minimumInteractiveComponentSize()
                    .clickable(role = Role.Button, onClick = onLink)
                    .padding(horizontal = 4.dp),
            )
        }
    }
}
