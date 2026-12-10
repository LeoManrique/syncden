package app.syncden.ui.gates

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.syncden.contract.ContractCopy
import app.syncden.contract.DeviceLimitDetail
import app.syncden.ui.AccountViewModel
import app.syncden.ui.SignInState
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.SpinningIcon
import app.syncden.ui.components.StatusGlyph
import app.syncden.ui.fillCopy
import app.syncden.ui.openInBrowser
import app.syncden.ui.status.StatusTone
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import kotlinx.coroutines.launch

/**
 * Google's light sign-in button colours, the same in either theme: the
 * outline and the spinner in flight, and the label.
 */
private val GOOGLE_STROKE = Color(0xFF747775)
private val GOOGLE_TEXT = Color(0xFF1F1F1F)
private val GOOGLE_PRESSED = Color(0xFFF2F2F2)

/**
 * The sign-in card: the mark, the welcome and Google's button, or, when the
 * account has no room for this phone, the device limit with the way to free
 * a slot and to try again. A failed sign-in shows its reason under either.
 */
@Composable
internal fun SignInGate(state: SignInState, account: AccountViewModel) {
    val activity = LocalActivity.current
    val signIn = { activity?.let(account::signIn) }
    GateFrame(centered = false) {
        GateCard(padding = 28.dp, spacing = 14.dp) {
            val limit = state.deviceLimit
            if (limit != null) {
                DeviceLimitContent(limit, account, retryEnabled = activity != null && !state.inFlight, onRetry = { signIn() })
            } else {
                WelcomeContent(inFlight = state.inFlight, enabled = activity != null, onSignIn = { signIn() })
            }
            state.error?.let {
                Text(it, color = LocalTokens.current.statusError, fontSize = Metrics.fontLabel, textAlign = TextAlign.Center)
            }
        }
    }
}

@Composable
private fun WelcomeContent(inFlight: Boolean, enabled: Boolean, onSignIn: () -> Unit) {
    val tokens = LocalTokens.current
    BrandMark()
    Text(
        ContractCopy.gatesWelcomeTitle,
        color = tokens.textPrimary,
        fontSize = WELCOME_TITLE,
        fontWeight = FontWeight.SemiBold,
        textAlign = TextAlign.Center,
    )
    GateBody(ContractCopy.gatesWelcomeBody)
    GoogleButton(inFlight = inFlight, enabled = enabled, onClick = onSignIn, modifier = Modifier.padding(top = 6.dp))
}

/**
 * Google's light sign-in button: white, a 1 dp `#747775` outline, `#1F1F1F`
 * medium text, 4 dp corners and the mark beside the label, a light grey
 * while pressed. In flight the mark's place holds the spinning sync glyph,
 * and the button dims and ignores taps, as it does while it cannot sign in.
 */
@Composable
private fun GoogleButton(inFlight: Boolean, enabled: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(4.dp)
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val tappable = enabled && !inFlight
    Row(
        modifier = modifier
            .fillMaxWidth()
            .defaultMinSize(minHeight = 44.dp)
            .alpha(if (tappable) 1f else 0.5f)
            .clip(shape)
            .background(if (pressed) GOOGLE_PRESSED else Color.White)
            .border(1.dp, GOOGLE_STROKE, shape)
            .clickable(interactionSource = interaction, indication = null, enabled = tappable, role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (inFlight) {
            SpinningIcon(AppIcon.Sync, GOOGLE_STROKE, 18.dp)
        } else {
            // The mark keeps its own colours; the tint is ignored.
            AppIconView(AppIcon.Google, tint = GOOGLE_TEXT, size = 18.dp)
        }
        Text(
            if (inFlight) ContractCopy.gatesSigningIn else ContractCopy.gatesSignInWithGoogle,
            color = GOOGLE_TEXT,
            fontSize = 14.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

/** The device limit: how many of the plan's devices are in use, the web dashboard to free one, and another try. */
@Composable
private fun DeviceLimitContent(limit: DeviceLimitDetail, account: AccountViewModel, retryEnabled: Boolean, onRetry: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    StatusGlyph(AppIcon.Device, StatusTone.Warning, size = GATE_GLYPH)
    GateTitle(ContractCopy.relayErrorPillDeviceLimit)
    GateBody(fillCopy(ContractCopy.gatesDeviceLimitBody, "current" to limit.current, "max" to limit.max))
    ActionButton(
        ContractCopy.homeManageDevices,
        onClick = {
            scope.launch { context.openInBrowser(account.dashboardDevicesUrl())?.let(account::dashboardFailed) }
        },
        kind = ButtonKind.Primary,
        icon = AppIcon.External,
    )
    // A retry clears the limit as it starts, so the in-flight look is the Google button's.
    ActionButton(ContractCopy.gatesTryAgain, onClick = onRetry, kind = ButtonKind.Ghost, enabled = retryEnabled)
}
