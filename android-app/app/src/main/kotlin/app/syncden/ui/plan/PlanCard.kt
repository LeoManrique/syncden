package app.syncden.ui.plan

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleStartEffect
import app.syncden.contract.BillingMeResponse
import app.syncden.contract.ContractCopy
import app.syncden.ui.BadgeKind
import app.syncden.ui.BadgePill
import app.syncden.ui.StatusBadge
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.components.UsageBar
import app.syncden.ui.fileSizeLimit
import app.syncden.ui.fillCopy
import app.syncden.ui.formatSize
import app.syncden.ui.planTitle
import app.syncden.ui.pluralize
import app.syncden.ui.rememberTick
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/** Keeps [model] reading the plan while the signed-in app is started (in front). */
@Composable
fun WatchPlan(model: PlanViewModel) {
    LifecycleStartEffect(model) {
        model.watch()
        onStopOrDispose { model.unwatch() }
    }
}

/**
 * The Account tab's plan card: the status and plan badges, the plan with its
 * trial, the storage and devices meters, the largest file, and Manage plan,
 * which opens the web dashboard's Plan & billing page. Before the first read
 * lands it says it is loading, or why the read failed.
 */
@Composable
fun PlanCard(plan: PlanState, onManagePlan: () -> Unit) {
    val tokens = LocalTokens.current
    val me = plan.me
    SurfaceCard {
        Column(Modifier.padding(Metrics.cardPadding), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(ContractCopy.accountPlanTitle, color = tokens.textPrimary, fontSize = Metrics.fontBody, fontWeight = FontWeight.Medium)
                    Text(ContractCopy.accountPlanSubtitle, color = tokens.textMuted, fontSize = Metrics.fontCaption)
                }
                // A subscription in any state but active says which.
                me?.subscription_status?.takeIf { it.isNotEmpty() && it != "active" }?.let {
                    BadgePill(StatusBadge(it, BadgeKind.Warning))
                }
                me?.let { BadgePill(StatusBadge(it.plan_id, if (it.isPaid()) BadgeKind.Success else BadgeKind.Neutral)) }
            }
            when {
                me != null -> PlanDetails(me, onManagePlan)
                plan.loaded && plan.error != null -> {
                    Text(ContractCopy.accountPlanFailed, color = tokens.statusError, fontSize = Metrics.fontBody, fontWeight = FontWeight.Medium)
                    Text(plan.error, color = tokens.textMuted, fontSize = Metrics.fontLabel)
                }
                else -> Text(ContractCopy.accountPlanLoading, color = tokens.textMuted, fontSize = Metrics.fontLabel)
            }
        }
    }
}

@Composable
private fun PlanDetails(me: BillingMeResponse, onManagePlan: () -> Unit) {
    val tokens = LocalTokens.current
    val now = rememberTick()
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Bottom) {
        Text(planTitle(me.plan_name, me.plan_id), color = tokens.textPrimary, fontSize = 21.sp, fontWeight = FontWeight.SemiBold)
        me.trialDaysLeft(now)?.let { days ->
            Text(
                fillCopy(ContractCopy.accountTrialEnds, "days" to pluralize(days, "day")),
                color = tokens.statusWarning,
                fontSize = Metrics.fontLabel,
                modifier = Modifier.padding(bottom = 3.dp),
            )
        }
    }
    UsageMeter(
        ContractCopy.accountStorage,
        formatSize(me.storage_bytes_used),
        formatSize(me.storage_bytes_quota),
        me.storagePercent(),
        me.storageWarning(),
    )
    UsageMeter(ContractCopy.accountDevices, "${me.devices_used}", "${me.devices_quota}", me.devicesPercent(), warning = false)
    PlanLine(ContractCopy.accountMaxFileSize, fileSizeLimit(me.max_file_size) ?: ContractCopy.accountNoFileSizeLimit)
    ActionButton(
        text = ContractCopy.accountManagePlan,
        onClick = onManagePlan,
        modifier = Modifier.fillMaxWidth(),
        kind = ButtonKind.Secondary,
        icon = AppIcon.External,
        clickLabel = ContractCopy.accountManagePlanHelp,
    )
}

/** A labelled usage bar: "Storage", "284.9 MB / 2 GB", then the bar; the figures turn the warning colour with it. */
@Composable
private fun UsageMeter(title: String, used: String, quota: String, percent: Double, warning: Boolean) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        PlanLine(title, fillCopy(ContractCopy.accountUsage, "used" to used, "quota" to quota), warning)
        UsageBar(percent, warning)
    }
}

/** One of the plan's figures: its name, and its value at the far side. */
@Composable
private fun PlanLine(title: String, value: String, warning: Boolean = false) {
    val tokens = LocalTokens.current
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(title, color = tokens.textSecondary, fontSize = Metrics.fontLabel, modifier = Modifier.weight(1f))
        Text(value, color = if (warning) tokens.statusWarning else tokens.textMuted, fontSize = Metrics.fontLabel)
    }
}
