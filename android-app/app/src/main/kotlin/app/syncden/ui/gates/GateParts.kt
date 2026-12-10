package app.syncden.ui.gates

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.syncden.contract.ContractCopy
import app.syncden.contract.ContractLayout
import app.syncden.contract.ContractPolicy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.SpinningIcon
import app.syncden.ui.components.StatusGlyph
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.components.folds
import app.syncden.ui.status.StatusTone
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import kotlinx.coroutines.delay

/** The size of a gate's glyph and of the sign-in card's mark. */
internal val GATE_GLYPH = 48.dp

/** The sign-in card's welcome line, a step above a page title. */
internal val WELCOME_TITLE = 21.sp

/**
 * A gate's whole screen: the primary background inside the safe area, and
 * [content] scrolling when it runs past the screen. Centred, it sits in the
 * middle; otherwise it starts a little below the top, as the sign-in card
 * does, so the card does not jump when its content changes.
 */
@Composable
internal fun GateFrame(centered: Boolean = true, content: @Composable ColumnScope.() -> Unit) {
    val tokens = LocalTokens.current
    Box(
        modifier = Modifier.fillMaxSize().background(tokens.bgPrimary).windowInsetsPadding(WindowInsets.safeDrawing),
        contentAlignment = if (centered) Alignment.Center else Alignment.TopCenter,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(Metrics.pagePadding)
                .padding(top = if (centered) 0.dp else 56.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
            content = content,
        )
    }
}

/** A gate's card, of bounded width, its content centred with [padding] around it. */
@Composable
internal fun GateCard(padding: Dp = 24.dp, spacing: Dp = 12.dp, content: @Composable ColumnScope.() -> Unit) {
    SurfaceCard(Modifier.widthIn(max = ContractLayout.centeredCardWidth.dp)) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(padding),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(spacing),
            content = content,
        )
    }
}

/** A gate's headline. */
@Composable
internal fun GateTitle(text: String) {
    val tokens = LocalTokens.current
    Text(text, color = tokens.textPrimary, fontSize = Metrics.fontTitle, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
}

/** A gate's explanation under its headline. */
@Composable
internal fun GateBody(text: String) {
    val tokens = LocalTokens.current
    Text(text, color = tokens.textMuted, fontSize = Metrics.fontBody, textAlign = TextAlign.Center)
}

/** Syncden's mark: the sync arrows on an accent square with rounded corners. */
@Composable
internal fun BrandMark(size: Dp = GATE_GLYPH) {
    val tokens = LocalTokens.current
    Box(
        modifier = Modifier.size(size).clip(RoundedCornerShape(size / 4)).background(tokens.accentPrimary),
        contentAlignment = Alignment.Center,
    ) {
        AppIconView(AppIcon.Sync, tint = tokens.bgPrimary, size = size / 2)
    }
}

/**
 * The spinner while a step the app needs runs, with [label] saying which.
 * It shows only after the contract's grace period, fading in, so a step that
 * finishes within it never flashes it; the plain background shows meanwhile.
 */
@Composable
internal fun LoadingGate(label: String) {
    val tokens = LocalTokens.current
    var visible by remember { mutableStateOf(false) }
    // Cancelled with the gate, the spinner never shown, when the step finishes first.
    LaunchedEffect(Unit) {
        delay(ContractPolicy.spinnerGrace)
        visible = true
    }
    GateFrame {
        AnimatedVisibility(visible = visible, enter = fadeIn(tween(durationMillis = 150))) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                SpinningIcon(AppIcon.Sync, tokens.accentPrimary, 40.dp)
                Text(label, color = tokens.textMuted, fontSize = Metrics.fontBody)
            }
        }
    }
}

/**
 * A step the app cannot run without failed: what happened in [title] and
 * [message], the raw reason behind Details, and [retry], which runs the step
 * again.
 */
@Composable
internal fun ErrorGate(title: String, message: String, detail: String, retry: () -> Unit) {
    GateFrame {
        GateCard {
            StatusGlyph(AppIcon.Alert, StatusTone.Error, size = GATE_GLYPH)
            GateTitle(title)
            GateBody(message)
            if (detail.isNotEmpty()) Details(detail)
            ActionButton(ContractCopy.gatesRetry, onClick = retry, kind = ButtonKind.Primary, modifier = Modifier.padding(top = 4.dp))
        }
    }
}

/** A left-aligned disclosure: "Details" with its chevron, opening onto [detail] in a selectable mono caption. */
@Composable
private fun Details(detail: String) {
    val tokens = LocalTokens.current
    var open by rememberSaveable { mutableStateOf(false) }
    val turn by animateFloatAsState(if (open) 90f else 0f, label = "chevron")
    Column(Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .minimumInteractiveComponentSize()
                .clip(RoundedCornerShape(Metrics.radiusControl))
                .folds(open) { open = !open }
                .padding(horizontal = 8.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppIconView(AppIcon.ChevronRight, tint = tokens.textMuted, size = 14.dp, modifier = Modifier.rotate(turn))
            Text(ContractCopy.gatesDetails, color = tokens.textMuted, fontSize = Metrics.fontLabel)
        }
        AnimatedVisibility(visible = open) {
            SelectionContainer {
                Text(
                    detail,
                    color = tokens.textMuted,
                    fontSize = Metrics.fontCaption,
                    fontFamily = FontFamily.Monospace,
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                )
            }
        }
    }
}
