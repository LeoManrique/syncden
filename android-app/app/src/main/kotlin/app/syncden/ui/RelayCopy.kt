package app.syncden.ui

import app.syncden.contract.ContractCopy
import app.syncden.contract.RelayStatusInfo
import app.syncden.ui.status.StatusTone

// The relay's state in the contract's words. Unknown reasons and codes read
// as the general words, so an additive one never breaks the screen.

/** An offline relay in a word or two: the server, or this device's connection. */
fun relayOfflinePillLabel(reason: String?): String =
    if (reason == "server") ContractCopy.relayOfflinePillServer else ContractCopy.relayOfflinePillOther

/** An offline relay in a sentence: what is tracked meanwhile, and when it syncs. */
fun relayOfflineBody(reason: String?): String =
    if (reason == "server") ContractCopy.relayOfflineBodyServer else ContractCopy.relayOfflineBodyOther

/** A relay refusal in a few words; an unknown code reads as the general one. */
fun relayErrorPillLabel(code: String?): String =
    when (code) {
        "unauthorized" -> ContractCopy.relayErrorPillUnauthorized
        "device_limit_exceeded" -> ContractCopy.relayErrorPillDeviceLimit
        else -> ContractCopy.relayErrorPillOther
    }

/** A relay refusal in a sentence; an unknown code reads as the general one. */
fun relayErrorHeadline(code: String?): String =
    when (code) {
        "unauthorized" -> ContractCopy.relayErrorHeadlineUnauthorized
        "device_limit_exceeded" -> ContractCopy.relayErrorHeadlineDeviceLimit
        else -> ContractCopy.relayErrorHeadlineOther
    }

/** The connection in a pill: its [label] and the [tone] it is drawn in. */
data class ConnectionPill(val label: String, val tone: StatusTone)

/**
 * The pill of Settings' Connection section: connected,
 * connecting, offline and refused have their own words; anything else,
 * a status not read yet included, reads as disconnected.
 */
fun connectionPill(relay: RelayStatusInfo?): ConnectionPill =
    when (relay?.status) {
        "connected" -> ConnectionPill(ContractCopy.relayPillConnected, StatusTone.Fine)
        "connecting" -> ConnectionPill(ContractCopy.relayPillConnecting, StatusTone.Busy)
        "offline" -> ConnectionPill(relayOfflinePillLabel(relay.offline_reason), StatusTone.Warning)
        "error" -> ConnectionPill(relayErrorPillLabel(relay.error?.code), StatusTone.Error)
        else -> ConnectionPill(ContractCopy.relayPillDisconnected, StatusTone.Quiet)
    }
