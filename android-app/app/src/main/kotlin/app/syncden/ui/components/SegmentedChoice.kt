package app.syncden.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * A segmented picker: one choice of a few [options], each a
 * value and its label, side by side in a track and sharing its width. A
 * screen reader hears a group of radio buttons. Each segment is at least
 * 44 dp tall, as a button is. Disabled, it dims to half and ignores taps.
 */
@Composable
fun <T> SegmentedChoice(
    options: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val tokens = LocalTokens.current
    val track = RoundedCornerShape(Metrics.radiusControl)
    val segment = RoundedCornerShape(Metrics.radiusControl - 2.dp)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .alpha(if (enabled) 1f else 0.5f)
            .clip(track)
            .background(tokens.bgSecondary)
            .border(1.dp, tokens.surfaceBorder, track)
            .padding(3.dp)
            .selectableGroup(),
    ) {
        for ((value, label) in options) {
            val chosen = value == selected
            Box(
                modifier = Modifier
                    .weight(1f)
                    .defaultMinSize(minHeight = 44.dp)
                    .clip(segment)
                    .background(if (chosen) tokens.accentSubtle else Color.Transparent)
                    .selectable(selected = chosen, enabled = enabled, role = Role.RadioButton, onClick = { onSelect(value) })
                    .padding(horizontal = 8.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    label,
                    color = if (chosen) tokens.accentPrimary else tokens.textSecondary,
                    fontSize = Metrics.fontLabel,
                    fontWeight = FontWeight.Medium,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}
