package app.syncden.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/** A row of [FilterChip]s, one picked at a time, scrolling sideways when they outgrow the width. */
@Composable
fun FilterChipRow(chips: @Composable RowScope.() -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = chips,
    )
}

/**
 * A capsule filter: [label], then [count] when
 * it has one, in the accent while [selected], which a screen reader says
 * too. A row of them sits in a [FilterChipRow].
 */
@Composable
fun FilterChip(label: String, selected: Boolean, count: Int? = null, onClick: () -> Unit) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier
            .minimumInteractiveComponentSize()
            .clip(CircleShape)
            .background(if (selected) tokens.accentSubtle else tokens.bgSecondary)
            .border(1.dp, if (selected) tokens.accentPrimary.copy(alpha = 0.4f) else tokens.surfaceBorder, CircleShape)
            .selectable(selected = selected, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            label,
            color = if (selected) tokens.accentPrimary else tokens.textSecondary,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
        )
        count?.let {
            Text(
                it.toString(),
                color = if (selected) tokens.accentPrimary.copy(alpha = 0.8f) else tokens.textMuted,
                fontSize = Metrics.fontLabel,
                maxLines = 1,
            )
        }
    }
}
