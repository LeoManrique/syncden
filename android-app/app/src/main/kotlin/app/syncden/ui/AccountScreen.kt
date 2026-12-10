package app.syncden.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.LinkRow
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.devices.Devices
import app.syncden.ui.devices.deviceName
import app.syncden.ui.plan.PlanCard
import app.syncden.ui.plan.PlanState
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * The Account tab: who is signed in, the plan and its usage with Manage
 * plan, the ways to its devices and to Settings, and Sign Out last, full
 * width. A refused sign-out leaves the user signed in, with the core's
 * reason under the button.
 */
@Composable
fun AccountScreen(
    account: AccountState.SignedIn,
    plan: PlanState,
    devices: Devices,
    onSignOut: () -> Unit,
    onManagePlan: () -> Unit,
    onDevices: () -> Unit,
    onSettings: () -> Unit,
) {
    val tokens = LocalTokens.current
    PageScaffold(title = ContractCopy.shellPageAccount) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
        ) {
            ProfileCard(account.email)
            PlanCard(plan, onManagePlan)
            SurfaceCard {
                LinkRow(
                    icon = AppIcon.Device,
                    title = ContractCopy.accountDevices,
                    detail = if (devices.known) joinNames(devices.devices.map(::deviceName)) else null,
                    onClick = onDevices,
                )
                Hairline()
                LinkRow(AppIcon.Settings, ContractCopy.shellPageSettings, PhoneCopy.SETTINGS_ROW_DETAIL, onSettings)
            }
            ActionButton(
                text = if (account.signOut.inFlight) PhoneCopy.SIGNING_OUT else ContractCopy.accountSignOut,
                onClick = onSignOut,
                kind = ButtonKind.Danger,
                icon = AppIcon.Logout,
                enabled = !account.signOut.inFlight,
                modifier = Modifier.fillMaxWidth(),
            )
            account.signOut.error?.let { Text(it, color = tokens.statusError, fontSize = Metrics.fontLabel) }
        }
    }
}

/** The signed-in email, selectable, and how it signed in. */
@Composable
private fun ProfileCard(email: String) {
    val tokens = LocalTokens.current
    SurfaceCard {
        Row(
            modifier = Modifier.padding(Metrics.cardPadding),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppIconView(AppIcon.Account, tint = tokens.textMuted, size = 40.dp)
            Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                SelectionContainer {
                    Text(
                        email,
                        color = tokens.textPrimary,
                        fontSize = Metrics.fontBody,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.MiddleEllipsis,
                    )
                }
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    AppIconView(AppIcon.Google, tint = tokens.textMuted, size = 12.dp)
                    Text(ContractCopy.shellSignedInWithGoogle, color = tokens.textMuted, fontSize = Metrics.fontCaption)
                }
            }
        }
    }
}
