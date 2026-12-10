package app.syncden.ui.settings

import app.syncden.contract.ContractCopy
import app.syncden.contract.RelayErrorInfo
import app.syncden.ui.components.BannerKind
import app.syncden.ui.status.relay
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

private fun labels(rows: List<ConnectionRow>): List<String> = rows.map { it.label }

class ConnectionSectionTest {
    @Test
    fun a_connected_relay_has_no_notice() {
        assertNull(connectionNotice(relay("connected")))
    }

    @Test
    fun an_offline_relay_says_since_when() {
        val notice = connectionNotice(relay("offline", offlineReason = "network", offlineSince = "2026-10-01T09:30:00Z"), ZoneOffset.UTC)
        assertEquals(BannerKind.Warning, notice?.kind)
        assertEquals(ContractCopy.relayOfflineBodyOther, notice?.title)
        assertEquals(1, notice?.lines?.size)
    }

    @Test
    fun an_offline_time_that_does_not_parse_is_left_out() {
        val notice = connectionNotice(relay("offline", offlineReason = "server", offlineSince = "soon"))
        assertEquals(ContractCopy.relayOfflineBodyServer, notice?.title)
        assertEquals(emptyList<String>(), notice?.lines)
    }

    @Test
    fun a_refusal_adds_the_relays_words_and_detail() {
        val refused = relay("error").copy(error = RelayErrorInfo("teapot", "I'm a teapot", "418 at /poll"))
        val notice = connectionNotice(refused)
        assertEquals(BannerKind.Error, notice?.kind)
        assertEquals(ContractCopy.relayErrorHeadlineOther, notice?.title)
        assertEquals(listOf("I'm a teapot"), notice?.lines)
        assertEquals("418 at /poll", notice?.detail)
    }

    @Test
    fun a_refusal_whose_words_repeat_the_headline_shows_them_once() {
        val headline = ContractCopy.relayErrorHeadlineDeviceLimit
        val refused = relay("error").copy(error = RelayErrorInfo("device_limit_exceeded", headline, ""))
        val notice = connectionNotice(refused)
        assertEquals(emptyList<String>(), notice?.lines)
        assertNull(notice?.detail)
    }

    @Test
    fun the_rows_are_the_server_the_device_its_id_and_the_last_sync() {
        val rows = connectionRows(relay("connected").copy(last_sync = "2026-10-01T09:30:00Z"), "Pixel", ZoneOffset.UTC)
        assertEquals(
            listOf(ContractCopy.settingsServer, ContractCopy.settingsDeviceName, ContractCopy.settingsDeviceId, ContractCopy.settingsLastSync),
            labels(rows),
        )
    }

    @Test
    fun unknown_values_leave_their_rows_out() {
        assertEquals(listOf(ContractCopy.settingsServer, ContractCopy.settingsDeviceId), labels(connectionRows(relay("connected"), null)))
    }

    @Test
    fun a_status_not_read_yet_has_no_rows() {
        assertEquals(emptyList<ConnectionRow>(), connectionRows(null, null))
    }
}
