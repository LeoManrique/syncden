package app.syncden.ui.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.RelayStatusInfo
import app.syncden.ui.PhoneCopy
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.BannerKind
import app.syncden.ui.components.FieldRow
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.Section
import app.syncden.ui.components.StatusPill
import app.syncden.ui.components.toneBackground
import app.syncden.ui.components.toneColor
import app.syncden.ui.connectionPill
import app.syncden.ui.fillCopy
import app.syncden.ui.formatDateTime
import app.syncden.ui.formatTime
import app.syncden.ui.relayErrorHeadline
import app.syncden.ui.relayOfflineBody
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import java.time.ZoneId

/**
 * Why the relay is not syncing, over the connection's rows: offline with
 * since when, or refused with the relay's own words where they add to the
 * [title]. [detail] is the refusal's technical line.
 */
data class ConnectionNotice(
    val kind: BannerKind,
    val icon: AppIcon,
    val title: String,
    val lines: List<String> = emptyList(),
    val detail: String? = null,
)

/** One row of the Connection section. */
data class ConnectionRow(val label: String, val value: String, val monospace: Boolean = false, val note: String? = null)

/** The notice for an offline or refused relay; `null` for every other state. */
fun connectionNotice(relay: RelayStatusInfo, zone: ZoneId = ZoneId.systemDefault()): ConnectionNotice? =
    when (relay.status) {
        "offline" -> ConnectionNotice(
            BannerKind.Warning,
            AppIcon.Info,
            relayOfflineBody(relay.offline_reason),
            lines = listOfNotNull(
                relay.offline_since?.let { formatTime(it, zone) }?.let { fillCopy(ContractCopy.settingsOfflineSince, "time" to it) },
            ),
        )
        "error" -> {
            val headline = relayErrorHeadline(relay.error?.code)
            ConnectionNotice(
                BannerKind.Error,
                AppIcon.Alert,
                headline,
                lines = listOfNotNull(relay.error?.message?.takeIf { it.isNotEmpty() && it != headline }),
                detail = relay.error?.detail?.takeIf { it.isNotEmpty() },
            )
        }
        else -> null
    }

/**
 * The server, this device's name and id, and the last sync; each row is
 * left out while its value is unknown.
 */
fun connectionRows(relay: RelayStatusInfo?, deviceName: String?, zone: ZoneId = ZoneId.systemDefault()): List<ConnectionRow> =
    listOfNotNull(
        relay?.relay_url?.takeIf { it.isNotEmpty() }?.let { ConnectionRow(ContractCopy.settingsServer, it, note = ContractCopy.settingsServerNote) },
        deviceName?.takeIf { it.isNotEmpty() }?.let { ConnectionRow(ContractCopy.settingsDeviceName, it) },
        relay?.device_id?.takeIf { it.isNotEmpty() }?.let { ConnectionRow(ContractCopy.settingsDeviceId, it, monospace = true) },
        relay?.last_sync?.let { formatDateTime(it, zone) }?.let { ConnectionRow(ContractCopy.settingsLastSync, it) },
    )

/**
 * Settings' Connection section: the connection's pill by the caption, why
 * it is not syncing when it is not, and its rows, all read-only.
 */
@Composable
fun ConnectionSection(relay: RelayStatusInfo?, deviceName: String?) {
    val tokens = LocalTokens.current
    val pill = connectionPill(relay)
    val notice = relay?.let { connectionNotice(it) }
    val rows = connectionRows(relay, deviceName)
    Section(
        ContractCopy.settingsConnectionTitle,
        trailing = { StatusPill(pill.label, toneColor(pill.tone), toneBackground(pill.tone)) },
    ) {
        notice?.let { NoticeBox(it, Modifier.padding(Metrics.cardPadding)) }
        if (notice == null && rows.isEmpty()) {
            Text(PhoneCopy.CONNECTION_UNREAD, color = tokens.textMuted, fontSize = Metrics.fontLabel, modifier = Modifier.padding(Metrics.cardPadding))
        }
        rows.forEachIndexed { index, row ->
            if (index > 0 || notice != null) Hairline()
            FieldRow(row.label, row.value, monospace = row.monospace, note = row.note)
        }
    }
}

@Composable
private fun NoticeBox(notice: ConnectionNotice, modifier: Modifier) {
    val tokens = LocalTokens.current
    val (color, background) =
        when (notice.kind) {
            BannerKind.Warning -> tokens.statusWarning to tokens.statusWarningBg
            BannerKind.Error -> tokens.statusError to tokens.statusErrorBg
        }
    val error = notice.kind == BannerKind.Error
    Row(
        modifier = modifier.fillMaxWidth().clip(RoundedCornerShape(Metrics.radiusBanner)).background(background).padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        AppIconView(notice.icon, tint = color, size = 16.dp, modifier = Modifier.padding(top = 1.dp))
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                notice.title,
                color = if (error) color else tokens.textPrimary,
                fontSize = Metrics.fontLabel,
                fontWeight = if (error) FontWeight.Medium else null,
            )
            notice.lines.forEach { Text(it, color = tokens.textSecondary, fontSize = Metrics.fontCaption) }
            notice.detail?.let {
                SelectionContainer {
                    Text(
                        it,
                        color = tokens.textFaint,
                        fontSize = Metrics.fontCaption,
                        fontFamily = FontFamily.Monospace,
                        maxLines = 2,
                        overflow = TextOverflow.MiddleEllipsis,
                    )
                }
            }
        }
    }
}
