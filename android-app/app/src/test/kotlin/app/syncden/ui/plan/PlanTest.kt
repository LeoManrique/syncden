package app.syncden.ui.plan

import app.syncden.contract.BillingMeResponse
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private val NOW: Instant = Instant.parse("2026-10-04T12:00:00Z")

internal fun billing(
    planId: String = "free",
    used: Long = 0,
    quota: Long = 1000,
    status: String? = null,
    periodEnd: Long? = null,
) = BillingMeResponse(
    plan_id = planId,
    plan_name = "",
    subscription_status = status,
    current_period_end = periodEnd,
    storage_bytes_used = used,
    storage_bytes_quota = quota,
    devices_used = 1,
    devices_quota = 4,
    max_file_size = 0,
)

class PlanTest {
    @Test
    fun storage_in_use_is_a_share_of_the_quota() {
        assertEquals(25.0, billing(used = 250).storagePercent(), 0.0)
    }

    @Test
    fun storage_past_the_quota_reads_as_full() {
        assertEquals(100.0, billing(used = 5000).storagePercent(), 0.0)
    }

    @Test
    fun a_quota_of_nothing_reads_as_empty() {
        assertEquals(0.0, billing(used = 10, quota = 0).storagePercent(), 0.0)
    }

    @Test
    fun the_storage_warning_starts_at_ninety_percent() {
        assertTrue(billing(used = 900).storageWarning())
    }

    @Test
    fun storage_below_ninety_percent_has_no_warning() {
        assertFalse(billing(used = 899).storageWarning())
    }

    @Test
    fun the_devices_meter_counts_the_limit() {
        assertEquals(25.0, billing().devicesPercent(), 0.0)
    }

    @Test
    fun any_plan_but_free_is_paid() {
        assertTrue(billing(planId = "pro").isPaid())
    }

    @Test
    fun the_free_plan_is_not_paid() {
        assertFalse(billing().isPaid())
    }

    @Test
    fun a_plan_with_no_id_is_not_paid() {
        assertFalse(billing(planId = "").isPaid())
    }

    @Test
    fun a_trial_with_no_period_end_counts_no_days() {
        assertNull(billing(status = "trialing").trialDaysLeft(NOW))
    }

    @Test
    fun a_trial_counts_its_days_left_rounded_up() {
        val end = NOW.plusSeconds(36 * 3600).epochSecond
        assertEquals(2, billing(status = "trialing", periodEnd = end).trialDaysLeft(NOW))
    }

    @Test
    fun a_trial_past_its_end_has_no_days_left() {
        val end = NOW.minusSeconds(60).epochSecond
        assertEquals(0, billing(status = "trialing", periodEnd = end).trialDaysLeft(NOW))
    }

    @Test
    fun an_active_subscription_has_no_trial() {
        assertNull(billing(status = "active", periodEnd = NOW.plusSeconds(3600).epochSecond).trialDaysLeft(NOW))
    }
}
