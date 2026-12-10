package app.syncden.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.syncden.ui.PhoneCopy
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * A row that leads to another page: [icon], [title] over an optional
 * [detail], and a chevron. Full width, so a card of them reaches its edges.
 */
@Composable
fun LinkRow(icon: AppIcon?, title: String, detail: String?, onClick: () -> Unit) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick)
            .padding(Metrics.cardPadding),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { AppIconView(it, tint = tokens.textSecondary, size = 20.dp) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, color = tokens.textPrimary, fontSize = Metrics.fontBody)
            detail?.let {
                Text(it, color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
        AppIconView(AppIcon.ChevronRight, tint = tokens.textFaint, size = 16.dp)
    }
}

/**
 * A titled section: a small caption over a card of [content]. [trailing]
 * sits at the caption's end, [note] under the card.
 */
@Composable
fun Section(
    title: String,
    note: String? = null,
    trailing: (@Composable () -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = LocalTokens.current
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            modifier = Modifier.padding(horizontal = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                title,
                color = tokens.textMuted,
                fontSize = Metrics.fontLabel,
                fontWeight = FontWeight.Medium,
                modifier = Modifier.weight(1f),
            )
            trailing?.invoke()
        }
        SurfaceCard(content = content)
        note?.let { Text(it, color = tokens.textMuted, fontSize = Metrics.fontCaption, modifier = Modifier.padding(horizontal = 4.dp)) }
    }
}

/**
 * A labelled value: [label] over [value], selectable, and an optional
 * [note]; [onEdit] makes the row a button with Edit ([editLabel]) at its end.
 */
@Composable
fun FieldRow(
    label: String,
    value: String,
    monospace: Boolean = false,
    note: String? = null,
    editLabel: String? = null,
    onEdit: (() -> Unit)? = null,
) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .then(if (onEdit != null) Modifier.clickable(role = Role.Button, onClick = onEdit) else Modifier)
            .padding(Metrics.cardPadding),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(label, color = tokens.textMuted, fontSize = Metrics.fontCaption)
            SelectionContainer {
                Text(
                    value,
                    color = tokens.textPrimary,
                    fontSize = Metrics.fontBody,
                    fontFamily = if (monospace) FontFamily.Monospace else null,
                    overflow = TextOverflow.MiddleEllipsis,
                    maxLines = 3,
                )
            }
            note?.let { Text(it, color = tokens.textMuted, fontSize = Metrics.fontCaption) }
        }
        if (onEdit != null && editLabel != null) {
            Text(editLabel, color = tokens.accentPrimary, fontSize = Metrics.fontBody)
        }
    }
}

/**
 * A row that picks what it shows, whose details then open: tinted with
 * [highlight] while [selected], which a screen reader says too.
 */
fun Modifier.picks(selected: Boolean, highlight: Color, onSelect: () -> Unit): Modifier =
    this
        .background(if (selected) highlight else Color.Transparent)
        .selectable(selected = selected, role = Role.Button, onClick = onSelect)

/** A row that folds: a tap opens or closes it, and a screen reader says which way it is. */
fun Modifier.folds(open: Boolean, onToggle: () -> Unit): Modifier =
    this
        .clickable(role = Role.Button, onClick = onToggle)
        .semantics { stateDescription = if (open) PhoneCopy.EXPANDED else PhoneCopy.COLLAPSED }

/** A row's lead: [icon] on a quiet rounded tile, so the words stay the row's colour. */
@Composable
fun IconTile(icon: AppIcon) {
    val tokens = LocalTokens.current
    Box(
        modifier = Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(tokens.surfaceHover),
        contentAlignment = Alignment.Center,
    ) {
        AppIconView(icon, tint = tokens.textMuted, size = 14.dp)
    }
}
