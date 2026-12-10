package app.syncden.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.contract.ContractPolicy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import java.time.Instant
import kotlinx.coroutines.delay

/** The first read failed: what could not load ([title]), and Retry. */
@Composable
fun LoadFailed(title: String, onRetry: () -> Unit) {
    val tokens = LocalTokens.current
    SurfaceCard {
        Column(
            modifier = Modifier.fillMaxWidth().padding(Metrics.cardPadding),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            AppIconView(AppIcon.Failed, tint = tokens.statusError, size = 24.dp)
            Text(title, color = tokens.textPrimary, fontSize = Metrics.fontBody)
            ActionButton(ContractCopy.filesRetry, onClick = onRetry)
        }
    }
}

/** A list with nothing in it: its glyph, what would show, and where it comes from when that helps. */
@Composable
fun EmptyCard(icon: AppIcon, title: String, body: String? = null) {
    val tokens = LocalTokens.current
    SurfaceCard {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = Metrics.cardPadding, vertical = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            AppIconView(icon, tint = tokens.textFaint, size = 24.dp)
            Text(title, color = tokens.textPrimary, fontSize = Metrics.fontBody, fontWeight = FontWeight.Medium)
            body?.let { Text(it, color = tokens.textMuted, fontSize = Metrics.fontLabel) }
        }
    }
}

/** The clock relative times read, moved every [ContractPolicy.tickInterval] while the screen shows. */
@Composable
fun rememberTick(): Instant {
    val now by produceState(Instant.now()) {
        while (true) {
            delay(ContractPolicy.tickInterval)
            value = Instant.now()
        }
    }
    return now
}
