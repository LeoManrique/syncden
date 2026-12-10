package app.syncden.ui.components

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.syncden.ui.status.StatusTone
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import kotlin.math.roundToInt

/** A tone's mark and words: the status card's glyph and border, the Home tab's dot. */
@Composable
fun toneColor(tone: StatusTone): Color {
    val tokens = LocalTokens.current
    return when (tone) {
        StatusTone.Error -> tokens.statusError
        StatusTone.Warning -> tokens.statusWarning
        StatusTone.Busy -> tokens.accentPrimary
        StatusTone.Fine -> tokens.statusSuccess
        StatusTone.Quiet -> tokens.textMuted
    }
}

/** The tinted disc behind a tone's mark. */
@Composable
fun toneBackground(tone: StatusTone): Color {
    val tokens = LocalTokens.current
    return when (tone) {
        StatusTone.Error -> tokens.statusErrorBg
        StatusTone.Warning -> tokens.statusWarningBg
        StatusTone.Busy -> tokens.accentSubtle
        StatusTone.Fine -> tokens.statusSuccessBg
        StatusTone.Quiet -> tokens.surfaceHover
    }
}

/** [icon] turning once a second, for a state that is moving. */
@Composable
fun SpinningIcon(icon: AppIcon, tint: Color, size: Dp) {
    // Read in the layer's block, so each frame redraws without recomposing.
    val turn = rememberInfiniteTransition(label = "spin").animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(tween(durationMillis = 1000, easing = LinearEasing)),
        label = "turn",
    )
    AppIconView(icon, tint = tint, size = size, modifier = Modifier.graphicsLayer { rotationZ = turn.value })
}

/**
 * The large round mark of Home's status card and the gates: the tone's colour on its
 * tinted disc, the sync arrows turning instead of [icon] while busy.
 */
@Composable
fun StatusGlyph(icon: AppIcon, tone: StatusTone, size: Dp = 40.dp) {
    val color = toneColor(tone)
    Box(
        modifier = Modifier.size(size).clip(CircleShape).background(toneBackground(tone)),
        contentAlignment = Alignment.Center,
    ) {
        val glyph = size * 0.42f
        if (tone == StatusTone.Busy) SpinningIcon(AppIcon.Sync, color, glyph) else AppIconView(icon, color, size = glyph)
    }
}

/**
 * A thin bar with a segment sliding across: progress without a percentage,
 * since the core reports files left, not bytes moved.
 */
@Composable
fun IndeterminateBar(modifier: Modifier = Modifier) {
    val tokens = LocalTokens.current
    // Read in the offset's block, so each frame moves the segment without recomposing.
    val position = rememberInfiniteTransition(label = "slide").animateFloat(
        initialValue = -SEGMENT,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(durationMillis = 1400), RepeatMode.Restart),
        label = "position",
    )
    BoxWithConstraints(
        modifier = modifier.fillMaxWidth().height(3.dp).clip(CircleShape).background(tokens.surfaceHover),
    ) {
        Box(
            Modifier
                .offset { IntOffset((constraints.maxWidth * position.value).roundToInt(), 0) }
                .fillMaxHeight()
                .fillMaxWidth(SEGMENT)
                .clip(CircleShape)
                .background(tokens.accentPrimary),
        )
    }
}

/** The sliding segment's share of the bar. */
private const val SEGMENT = 0.35f

/**
 * A thin usage bar: [percent] of the track
 * filled, clamped to 0 to 100, in the warning colour when [warning].
 */
@Composable
fun UsageBar(percent: Double, warning: Boolean, modifier: Modifier = Modifier) {
    val tokens = LocalTokens.current
    Box(modifier = modifier.fillMaxWidth().height(6.dp).clip(CircleShape).background(tokens.surfaceHover)) {
        Box(
            Modifier
                .fillMaxHeight()
                .fillMaxWidth((percent / 100).toFloat().coerceIn(0f, 1f))
                .clip(CircleShape)
                .background(if (warning) tokens.statusWarning else tokens.accentPrimary),
        )
    }
}

/** How loud an [InlineBanner] is: its colours. */
enum class BannerKind { Warning, Error }

/**
 * An inline notice in its status colours: a glyph, the message, and an
 * optional action at its end.
 */
@Composable
fun InlineBanner(
    kind: BannerKind,
    icon: AppIcon,
    message: String,
    modifier: Modifier = Modifier,
    trailing: @Composable () -> Unit = {},
) {
    val tokens = LocalTokens.current
    val (color, background) =
        when (kind) {
            BannerKind.Warning -> tokens.statusWarning to tokens.statusWarningBg
            BannerKind.Error -> tokens.statusError to tokens.statusErrorBg
        }
    val shape = RoundedCornerShape(Metrics.radiusBanner)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(background)
            .border(1.dp, color.copy(alpha = 0.3f), shape)
            .padding(start = 14.dp, end = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AppIconView(icon, tint = color, size = 16.dp)
        Text(
            message,
            color = tokens.textPrimary,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.weight(1f).padding(vertical = 12.dp),
        )
        trailing()
    }
}

/**
 * A control's failed request: an alert glyph and the message in the error
 * colour, selectable so it can be pasted into a bug report.
 */
@Composable
fun InlineError(message: String, modifier: Modifier = Modifier) {
    val tokens = LocalTokens.current
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        AppIconView(AppIcon.Alert, tint = tokens.statusError, size = 12.dp, modifier = Modifier.padding(top = 2.dp))
        SelectionContainer {
            Text(message, color = tokens.statusError, fontSize = Metrics.fontCaption)
        }
    }
}

/** A row's lead: its glyph on a small square tinted in its colour. */
@Composable
fun StatusLead(icon: AppIcon, color: Color, background: Color) {
    Box(
        modifier = Modifier.size(28.dp).clip(RoundedCornerShape(6.dp)).background(background),
        contentAlignment = Alignment.Center,
    ) {
        AppIconView(icon, tint = color, size = 14.dp)
    }
}

/** A status capsule: [label] in its colour on the tinted background. */
@Composable
fun StatusPill(label: String, color: Color, background: Color) {
    Text(
        label,
        color = color,
        fontSize = 11.sp,
        fontWeight = FontWeight.Medium,
        maxLines = 1,
        modifier = Modifier.clip(CircleShape).background(background).padding(horizontal = 8.dp, vertical = 2.dp),
    )
}
