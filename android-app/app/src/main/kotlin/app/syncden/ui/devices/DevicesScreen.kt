package app.syncden.ui.devices

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import app.syncden.contract.AccountDevice
import app.syncden.contract.ContractCopy
import app.syncden.ui.BadgeKind
import app.syncden.ui.BadgePill
import app.syncden.ui.DashboardPage
import app.syncden.ui.StatusBadge
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.IconTile
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.dashboardUrl
import app.syncden.ui.openInBrowser
import app.syncden.ui.rememberTick
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * Keeps [model]'s poll running while the calling page is on screen and the
 * app is in front: the devices' presence moves with nothing on this
 * device's stream.
 */
@Composable
fun WatchDevices(model: DevicesViewModel) {
    LifecycleStartEffect(model) {
        model.watch()
        onStopOrDispose { model.unwatch() }
    }
}

/**
 * Account → Devices: every device on the account, this one first, each with
 * its presence and the folders it syncs by name. Devices are removed on
 * the web dashboard, which Manage opens.
 */
@Composable
fun DevicesScreen(back: Back, devices: Devices, relayUrl: String, nameOf: (String) -> String) {
    val tokens = LocalTokens.current
    val context = LocalContext.current
    PageScaffold(
        title = ContractCopy.accountDevices,
        back = back,
        actions = {
            Row(
                modifier = Modifier
                    .minimumInteractiveComponentSize()
                    .clickable(role = Role.Button) { context.openInBrowser(dashboardUrl(relayUrl, DashboardPage.Devices)) }
                    .padding(horizontal = 8.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(ContractCopy.accountDevicesManage, color = tokens.accentPrimary, fontSize = Metrics.fontBody)
                AppIconView(AppIcon.External, tint = tokens.accentPrimary, size = 14.dp)
            }
        },
    ) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (!devices.known) {
                Text(ContractCopy.devicesUnknown, color = tokens.textFaint, fontSize = Metrics.fontLabel)
            } else {
                SurfaceCard {
                    devices.devices.forEachIndexed { index, device ->
                        if (index > 0) Hairline()
                        DeviceRow(device, folders = deviceFolders(device, nameOf))
                    }
                }
                Text(ContractCopy.accountDevicesManageHelp, color = tokens.textMuted, fontSize = Metrics.fontCaption)
            }
        }
    }
}

/**
 * One device: its glyph, its name over its system (and when it was last
 * seen, offline) and [folders] when given, and its presence on the right.
 */
@Composable
fun DeviceRow(device: AccountDevice, folders: String? = null) {
    val tokens = LocalTokens.current
    val now = rememberTick()
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .semantics(mergeDescendants = true) {}
            .padding(horizontal = Metrics.cardPadding, vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconTile(deviceIcon(device.os))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                deviceName(device),
                color = tokens.textPrimary,
                fontSize = Metrics.fontBody,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.MiddleEllipsis,
            )
            Text(deviceDetail(device, now), color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 1, overflow = TextOverflow.Ellipsis)
            folders?.let {
                Text(it, color = tokens.textSecondary, fontSize = Metrics.fontCaption, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
        BadgePill(
            when {
                device.this_device -> StatusBadge(ContractCopy.devicesThisDevice, BadgeKind.Neutral)
                device.online -> StatusBadge(ContractCopy.devicesOnline, BadgeKind.Success)
                else -> StatusBadge(ContractCopy.devicesOffline, BadgeKind.Neutral)
            },
        )
    }
}
