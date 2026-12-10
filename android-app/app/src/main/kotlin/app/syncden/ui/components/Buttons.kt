package app.syncden.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import app.syncden.ui.theme.Tokens

/**
 * The button styles: [Primary] the accent fill, [Secondary] the
 * raised outline, [Ghost] text only, [Danger] the error tint that turns solid
 * while pressed.
 */
enum class ButtonKind { Primary, Secondary, Ghost, Danger }

/**
 * A button in one of the [ButtonKind] styles, at least 44 dp tall so it is an
 * easy tap. Disabled, it dims to half and ignores taps. [clickLabel] is what
 * a screen reader says the tap does.
 */
@Composable
fun ActionButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    kind: ButtonKind = ButtonKind.Secondary,
    icon: AppIcon? = null,
    enabled: Boolean = true,
    clickLabel: String? = null,
) {
    val tokens = LocalTokens.current
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val colors = colorsFor(kind, pressed, tokens)
    val shape = RoundedCornerShape(Metrics.radiusControl)
    Row(
        modifier = modifier
            .defaultMinSize(minHeight = 44.dp)
            .alpha(if (enabled) 1f else 0.5f)
            .clip(shape)
            .background(colors.background)
            .then(if (colors.border != null) Modifier.border(1.dp, colors.border, shape) else Modifier)
            .clickable(
                interactionSource = interaction,
                indication = null,
                enabled = enabled,
                onClickLabel = clickLabel,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(horizontal = 16.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { AppIconView(it, tint = colors.content, size = 16.dp) }
        Text(text, color = colors.content, fontSize = Metrics.fontBody, fontWeight = FontWeight.Medium)
    }
}

/**
 * A dialog's text button: [text] in [color], faint while disabled, so a
 * button that waits for a change looks it.
 */
@Composable
fun DialogButton(text: String, onClick: () -> Unit, color: Color, enabled: Boolean = true) {
    val tokens = LocalTokens.current
    TextButton(
        onClick = onClick,
        enabled = enabled,
        colors = ButtonDefaults.textButtonColors(contentColor = color, disabledContentColor = tokens.textFaint),
    ) {
        Text(text)
    }
}

private class ButtonColors(val background: Color, val content: Color, val border: Color? = null)

private fun colorsFor(kind: ButtonKind, pressed: Boolean, tokens: Tokens): ButtonColors =
    when (kind) {
        ButtonKind.Primary -> ButtonColors(
            background = tokens.accentPrimary.copy(alpha = if (pressed) 0.85f else 1f),
            content = tokens.bgPrimary,
        )
        ButtonKind.Secondary -> ButtonColors(
            background = if (pressed) tokens.surfaceHover else tokens.bgElevated,
            content = tokens.textPrimary,
            border = tokens.surfaceBorderStrong,
        )
        ButtonKind.Ghost -> ButtonColors(
            background = if (pressed) tokens.surfaceHover else Color.Transparent,
            content = tokens.textSecondary,
        )
        ButtonKind.Danger -> ButtonColors(
            background = if (pressed) tokens.statusError else tokens.statusErrorBg,
            content = if (pressed) Color.White else tokens.statusError,
        )
    }
