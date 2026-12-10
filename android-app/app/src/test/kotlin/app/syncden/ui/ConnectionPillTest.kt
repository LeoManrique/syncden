package app.syncden.ui

import app.syncden.contract.ContractCopy
import app.syncden.ui.status.StatusTone
import app.syncden.ui.status.relay
import org.junit.Assert.assertEquals
import org.junit.Test

class ConnectionPillTest {
    @Test
    fun a_connected_relay_reads_fine() {
        assertEquals(ConnectionPill(ContractCopy.relayPillConnected, StatusTone.Fine), connectionPill(relay("connected")))
    }

    @Test
    fun a_connecting_relay_reads_busy() {
        assertEquals(ConnectionPill(ContractCopy.relayPillConnecting, StatusTone.Busy), connectionPill(relay("connecting")))
    }

    @Test
    fun a_server_outage_names_the_relay() {
        val pill = connectionPill(relay("offline", offlineReason = "server"))
        assertEquals(ConnectionPill(ContractCopy.relayOfflinePillServer, StatusTone.Warning), pill)
    }

    @Test
    fun a_lost_network_reads_offline() {
        val pill = connectionPill(relay("offline", offlineReason = "network"))
        assertEquals(ConnectionPill(ContractCopy.relayOfflinePillOther, StatusTone.Warning), pill)
    }

    @Test
    fun a_refusal_reads_as_its_code() {
        val pill = connectionPill(relay("error", errorCode = "device_limit_exceeded"))
        assertEquals(ConnectionPill(ContractCopy.relayErrorPillDeviceLimit, StatusTone.Error), pill)
    }

    @Test
    fun an_unknown_refusal_reads_as_a_sync_error() {
        assertEquals(ContractCopy.relayErrorPillOther, connectionPill(relay("error", errorCode = "teapot")).label)
    }

    @Test
    fun a_status_not_read_yet_reads_disconnected() {
        assertEquals(ConnectionPill(ContractCopy.relayPillDisconnected, StatusTone.Quiet), connectionPill(null))
    }

    @Test
    fun a_signed_out_relay_reads_disconnected() {
        assertEquals(ContractCopy.relayPillDisconnected, connectionPill(relay("needs_login")).label)
    }

    @Test
    fun an_unknown_refusal_has_the_general_headline() {
        assertEquals(ContractCopy.relayErrorHeadlineOther, relayErrorHeadline("teapot"))
    }
}
