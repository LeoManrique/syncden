package app.syncden.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * A card: the secondary background, a hairline border and the
 * card radius, full width. [border] tints the hairline for a problem.
 * [content] lays out its own padding, so a card of tappable rows can reach
 * its edges.
 */
@Composable
fun SurfaceCard(
    modifier: Modifier = Modifier,
    border: Color? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = LocalTokens.current
    val shape = RoundedCornerShape(Metrics.radiusCard)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.bgSecondary)
            .border(1.dp, border ?: tokens.surfaceBorder, shape),
        content = content,
    )
}

/**
 * One slice of a card a lazy list draws in parts, so a long card scrolls
 * lazily: the card's background, its top corners on the [first] slice and
 * its bottom ones on the [last], and a [hairline] under it, by default under
 * every slice but the last.
 */
@Composable
fun CardSlice(first: Boolean, last: Boolean, hairline: Boolean = !last, content: @Composable ColumnScope.() -> Unit) {
    val top = if (first) Metrics.radiusCard else 0.dp
    val bottom = if (last) Metrics.radiusCard else 0.dp
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom))
            .background(LocalTokens.current.bgSecondary),
    ) {
        content()
        if (hairline) Hairline()
    }
}

/** A hairline between a card's rows or parts. */
@Composable
fun Hairline(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth().height(1.dp).background(LocalTokens.current.surfaceBorder))
}
