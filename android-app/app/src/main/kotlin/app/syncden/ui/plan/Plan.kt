package app.syncden.ui.plan

import app.syncden.contract.BillingMeResponse
import app.syncden.contract.ContractPolicy
import java.time.Duration
import java.time.Instant
import kotlin.math.ceil

/**
 * The account's plan as the relay last read it: [me] is `null` until the
 * first read lands and stays as last read when a later read fails; [error] is
 * why the latest read failed; [loaded] turns true at the first answer.
 */
data class PlanState(val me: BillingMeResponse? = null, val error: String? = null, val loaded: Boolean = false)

/** The share of the storage quota in use, 0 to 100; 0 for a quota of nothing. */
fun BillingMeResponse.storagePercent(): Double = percentOf(storage_bytes_used, storage_bytes_quota)

/** The share of the device limit in use, 0 to 100; 0 for a limit of nothing. */
fun BillingMeResponse.devicesPercent(): Double = percentOf(devices_used, devices_quota)

/** Whether the storage is at or past the warning: the storage issue and the meter's warning colour. */
fun BillingMeResponse.storageWarning(): Boolean = storagePercent() >= ContractPolicy.storageWarningPercent

/** Any plan but Free. */
fun BillingMeResponse.isPaid(): Boolean = plan_id.isNotEmpty() && plan_id != "free"

/**
 * Whole days left of a running trial at [now], rounded up and never below 0;
 * `null` when the subscription is not trialing or has no period end.
 */
fun BillingMeResponse.trialDaysLeft(now: Instant): Int? {
    if (subscription_status != "trialing") return null
    val end = current_period_end ?: return null
    val left = Duration.between(now, Instant.ofEpochSecond(end))
    if (left.isNegative || left.isZero) return 0
    return ceil(left.toMillis() / DAY_MILLIS).toInt()
}

private fun percentOf(used: Long, quota: Long): Double =
    if (quota <= 0) 0.0 else minOf(100.0, used.toDouble() / quota * 100)

private const val DAY_MILLIS = 86_400_000.0
