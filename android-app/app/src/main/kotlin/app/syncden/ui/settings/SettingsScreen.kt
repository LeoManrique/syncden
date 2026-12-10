package app.syncden.ui.settings

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import app.syncden.contract.ContractCopy
import app.syncden.contract.RelayStatusInfo
import app.syncden.ui.PhoneCopy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.FieldRow
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.LinkRow
import app.syncden.ui.components.Section
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * Settings, under Account: how Android lets the app sync in the background,
 * the way to the patterns every folder ignores ([globalPatterns] of them),
 * the connection ([relay], with this device's [deviceName]), and the app's
 * version. The background settings are re-read on every return to the page.
 */
@Composable
fun SettingsScreen(back: Back, relay: RelayStatusInfo?, deviceName: String?, globalPatterns: Int, onIgnorePatterns: () -> Unit) {
    PageScaffold(title = ContractCopy.shellPageSettings, back = back) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing + 4.dp),
        ) {
            Section(PhoneCopy.BACKGROUND_SYNC) {
                BatteryRow()
                if (BatteryOptimization.needsAutostart) {
                    Hairline()
                    AutostartRow()
                }
            }
            SurfaceCard {
                LinkRow(
                    icon = AppIcon.Forbid,
                    title = PhoneCopy.ignorePatternsRow(globalPatterns),
                    detail = ContractCopy.settingsIgnoreSubtitle,
                    onClick = onIgnorePatterns,
                )
            }
            ConnectionSection(relay, deviceName)
            AboutSection()
        }
    }
}

@Composable
private fun BatteryRow() {
    val context = LocalContext.current
    var exempt by remember { mutableStateOf(BatteryOptimization.isExempt(context)) }
    LifecycleResumeEffect(Unit) {
        exempt = BatteryOptimization.isExempt(context)
        onPauseOrDispose { }
    }
    if (exempt) {
        SettingRow(PhoneCopy.BATTERY, PhoneCopy.BATTERY_UNRESTRICTED)
    } else {
        SettingRow(PhoneCopy.BATTERY, PhoneCopy.BATTERY_OPTIMIZED, PhoneCopy.ALLOW_BACKGROUND) {
            context.openSettings(BatteryOptimization.requestExemption(context))
        }
    }
}

@Composable
private fun AutostartRow() {
    val context = LocalContext.current
    SettingRow(PhoneCopy.AUTOSTART, PhoneCopy.AUTOSTART_NOTE, PhoneCopy.OPEN_APP_SETTINGS) {
        context.openSettings(BatteryOptimization.appDetails(context))
    }
}

/** A setting the system keeps: its [title], what it is set to ([body]), and a button to the system's screen. */
@Composable
private fun SettingRow(title: String, body: String, action: String? = null, onAction: () -> Unit = {}) {
    val tokens = LocalTokens.current
    Column(Modifier.padding(Metrics.cardPadding), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(title, color = tokens.textPrimary, fontSize = Metrics.fontBody)
        Text(body, color = tokens.textMuted, fontSize = Metrics.fontCaption)
        action?.let { ActionButton(text = it, onClick = onAction, modifier = Modifier.padding(top = 4.dp)) }
    }
}

/** The app's version, which is also its core's: both ship in one build. */
@Composable
private fun AboutSection() {
    val context = LocalContext.current
    val version = remember { context.packageManager.getPackageInfo(context.packageName, 0).versionName }
    version?.let {
        Section(PhoneCopy.ABOUT) {
            FieldRow(ContractCopy.settingsVersion, "v$it", monospace = true)
        }
    }
}

/**
 * Open a system settings screen, or the app's own settings page when this
 * phone's build has no screen for [intent]: some makers drop the battery
 * exemption dialog.
 */
private fun Context.openSettings(intent: Intent) {
    try {
        startActivity(intent)
    } catch (e: ActivityNotFoundException) {
        startActivity(BatteryOptimization.appDetails(this))
    }
}
