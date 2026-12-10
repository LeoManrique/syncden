package app.syncden.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.syncden.contract.ContractCopy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.IndeterminateBar
import app.syncden.ui.components.InlineError
import app.syncden.ui.components.StatusGlyph
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.components.toneColor
import app.syncden.ui.status.IssueAction
import app.syncden.ui.status.IssueKind
import app.syncden.ui.status.StatusCardContent
import app.syncden.ui.status.StatusTone
import app.syncden.ui.status.label
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/** Another issue in the card's "Also" line: its kind, to pick it, and its few words. */
data class AlsoItem(val kind: IssueKind, val words: String)

/**
 * How the card's action is going: [busy] while its request is out, [errors]
 * each failure it left (a sign-out's, or each folder's resume).
 */
data class ActionProgress(val busy: Boolean = false, val errors: List<String> = emptyList())

/**
 * Home's status card: what needs the user, or what the
 * app is doing, in one box that keeps its place in every state. The glyph
 * and the title, the explanation at full width, the one fixing action under
 * it, and under a hairline the [facts] line and the "Also" line, each of
 * whose issues takes the card when tapped.
 */
@Composable
fun StatusCard(
    content: StatusCardContent,
    facts: String,
    also: List<AlsoItem>,
    progress: ActionProgress,
    onAction: (IssueAction) -> Unit,
    onDetails: () -> Unit,
    onPick: (IssueKind) -> Unit,
) {
    val tokens = LocalTokens.current
    val problem = content.tone == StatusTone.Error || content.tone == StatusTone.Warning
    SurfaceCard(border = if (problem) toneColor(content.tone).copy(alpha = 0.35f) else null) {
        Column(Modifier.padding(Metrics.cardPadding), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                StatusGlyph(content.icon, content.tone)
                Text(content.title, color = tokens.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
            }
            Explanation(content)
            if (content.showsProgress) Progress(onDetails)
            content.action?.let { action -> Action(action, progress, onAction) }
            if (content.showsFacts || also.isNotEmpty()) {
                Hairline()
                if (content.showsFacts) {
                    Text(facts, color = tokens.textMuted, fontSize = Metrics.fontCaption)
                }
                if (also.isNotEmpty()) AlsoLine(also, onPick)
            }
        }
    }
}

@Composable
private fun Explanation(content: StatusCardContent) {
    val tokens = LocalTokens.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(content.body, color = tokens.textSecondary, fontSize = Metrics.fontBody)
        content.detail?.let { detail ->
            SelectionContainer {
                Text(detail, color = tokens.textMuted, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
            }
        }
        for (note in content.notes) {
            Text(note, color = tokens.textMuted, fontSize = Metrics.fontCaption)
        }
    }
}

/** The sliding bar while files move, and the way to which ones. */
@Composable
private fun Progress(onDetails: () -> Unit) {
    val tokens = LocalTokens.current
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        IndeterminateBar(Modifier.weight(1f))
        Text(
            ContractCopy.homeDetails,
            color = tokens.accentPrimary,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
            modifier = Modifier
                .minimumInteractiveComponentSize()
                .clickable(role = Role.Button, onClick = onDetails)
                .padding(horizontal = 4.dp, vertical = 8.dp),
        )
    }
}

/** The one fixing action, full width, with what its request left under it. */
@Composable
private fun Action(action: IssueAction, progress: ActionProgress, onAction: (IssueAction) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        ActionButton(
            text = action.label,
            onClick = { onAction(action) },
            kind = ButtonKind.Primary,
            enabled = !progress.busy,
            modifier = Modifier.fillMaxWidth(),
        )
        for (error in progress.errors) InlineError(error)
    }
}

/** "Also  tesis paused · Offline", each a tap from taking the card. */
@Composable
private fun AlsoLine(also: List<AlsoItem>, onPick: (IssueKind) -> Unit) {
    val tokens = LocalTokens.current
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        Text(ContractCopy.homeAlso, color = tokens.textFaint, fontSize = Metrics.fontLabel)
        also.forEachIndexed { index, item ->
            if (index > 0) Text("·", color = tokens.textFaint, fontSize = Metrics.fontLabel)
            Text(
                item.words,
                color = tokens.textSecondary,
                fontSize = Metrics.fontLabel,
                fontWeight = FontWeight.Medium,
                modifier = Modifier
                    .minimumInteractiveComponentSize()
                    .clickable(role = Role.Button) { onPick(item.kind) }
                    .padding(vertical = 6.dp),
            )
        }
    }
}
