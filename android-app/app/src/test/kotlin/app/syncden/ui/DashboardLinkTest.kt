package app.syncden.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class DashboardLinkTest {
    @Test
    fun the_devices_page_sits_under_the_relay() {
        assertEquals("http://localhost:9997/dashboard/devices", dashboardUrl("http://localhost:9997", DashboardPage.Devices))
    }

    @Test
    fun the_plan_page_sits_under_the_relay() {
        assertEquals("http://localhost:9997/dashboard/plan", dashboardUrl("http://localhost:9997", DashboardPage.Plan))
    }

    @Test
    fun every_trailing_slash_is_absorbed() {
        assertEquals("http://localhost:9997/dashboard/plan", dashboardUrl("http://localhost:9997//", DashboardPage.Plan))
    }

    @Test
    fun an_unknown_relay_falls_back_to_the_managed_one() {
        assertEquals("https://relay.syncden.app/dashboard/devices", dashboardUrl("", DashboardPage.Devices))
    }
}
