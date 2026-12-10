package app.syncden.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.CardSlice
import app.syncden.ui.components.StatusGlyph
import app.syncden.ui.components.StatusLead
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.components.folderLocation
import app.syncden.ui.files.FileRef
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.status.StatusTone
import app.syncden.ui.status.SyncFacts
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * Sync details, pushed over Home by the status card: the transfers the core
 * keeps retrying, then the uploads too large for the plan, then those moving
 * or waiting their turn. [onShowFile] opens the Files tab on a stuck row's file.
 */
@Composable
fun SyncDetailsScreen(back: Back, queue: QueueState, facts: SyncFacts, onShowFile: (FileRef) -> Unit) {
    val tokens = LocalTokens.current
    val entries = queue.lists.entries
    val failed = entries.filter { it.group == QueueGroup.Retrying }
    val tooLarge = entries.filter { it.group == QueueGroup.TooLarge }
    val active = entries.filter { it.group != QueueGroup.Retrying && it.group != QueueGroup.TooLarge }
    PageScaffold(title = ContractCopy.shellPageSyncDetails, back = back) {
        when {
            !queue.loaded -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally).padding(top = 32.dp))
            entries.isEmpty() -> Empty()
            else -> LazyColumn(Modifier.weight(1f)) {
                item(key = "summary") {
                    Text(
                        queueSummary(queue.lists.counts),
                        color = tokens.textMuted,
                        fontSize = Metrics.fontLabel,
                        modifier = Modifier.padding(start = 4.dp, bottom = Metrics.stackSpacing),
                    )
                }
                section("failed", ContractCopy.syncDetailsFailedTitle, ContractCopy.syncDetailsFailedSubtitle, failed) {
                    FailedRow(it, facts, retryingStyle, onShowFile)
                }
                section(
                    "tooLarge",
                    ContractCopy.syncDetailsTooLargeTitle,
                    ContractCopy.syncDetailsTooLargeSubtitle,
                    tooLarge,
                ) { FailedRow(it, facts, tooLargeStyle, onShowFile) }
                val relayStatus = facts.relay?.status
                section("active", activeTitle(relayStatus), activeSubtitle(relayStatus), active) { ActiveRow(it, facts) }
                item(key = "end") { Spacer(Modifier.height(Metrics.pagePadding)) }
            }
        }
    }
}

/** Nothing moves until the relay answers. */
private fun activeTitle(relayStatus: String?): String =
    if (relayStatus == "connected") ContractCopy.syncDetailsActiveTitle else ContractCopy.syncDetailsWaitingTitle

/**
 * Only a connection that comes back on its own promises the files go on
 * their own; a refused device says why on Home.
 */
private fun activeSubtitle(relayStatus: String?): String? =
    when (relayStatus) {
        "offline", "connecting", "disconnected" -> ContractCopy.syncDetailsWaitingSubtitle
        else -> null
    }

/**
 * One card of rows, shown only while it has rows: its title over its rows,
 * each a slice of the card, so a long list scrolls lazily.
 */
private fun LazyListScope.section(
    key: String,
    title: String,
    subtitle: String?,
    entries: List<QueueEntry>,
    row: @Composable (QueueEntry) -> Unit,
) {
    if (entries.isEmpty()) return
    item(key = "$key:header") {
        val tokens = LocalTokens.current
        CardSlice(first = true, last = false) {
            Column(
                modifier = Modifier.padding(horizontal = Metrics.cardPadding, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(title, color = tokens.textPrimary, fontSize = Metrics.fontLabel, fontWeight = FontWeight.SemiBold)
                subtitle?.let { Text(it, color = tokens.textMuted, fontSize = Metrics.fontCaption) }
            }
        }
    }
    itemsIndexed(entries, key = { _, entry -> entry.id }) { index, entry ->
        CardSlice(first = false, last = index == entries.lastIndex) { row(entry) }
    }
    item(key = "$key:gap") { Spacer(Modifier.height(Metrics.stackSpacing)) }
}

/**
 * A transfer that failed, led by [lead]: what it is, where, which way, and
 * why when the core recorded it, else that it is retrying. A too-large
 * upload names the plan's limit while the relay has published one. **Show
 * file** opens the Files tab on it while its folder is configured.
 */
@Composable
private fun FailedRow(entry: QueueEntry, facts: SyncFacts, lead: StatusBadge, onShowFile: (FileRef) -> Unit) {
    val direction =
        if (entry.direction is QueueDirection.Upload) ContractCopy.syncDetailsUpload else ContractCopy.queueDownload
    val why = entry.failReason?.let { failReasonLabel(it, facts.relay?.max_file_size) } ?: ContractCopy.syncDetailsRetrying
    EntryRow(
        entry = entry,
        lead = lead,
        detail = listOf(location(entry, facts), direction, why).joinToString(" · "),
        wraps = true,
    ) {
        if (facts.folders.any { it.id == entry.folderId }) {
            ActionButton(
                ContractCopy.syncDetailsShowFile,
                onClick = { onShowFile(FileRef(entry.folderId, entry.path)) },
                kind = ButtonKind.Ghost,
            )
        }
    }
}

/** A transfer moving or waiting: its name, which way and where, and its status. */
@Composable
private fun ActiveRow(entry: QueueEntry, facts: SyncFacts) {
    val style = entry.style
    val parts = buildList {
        add(style.label)
        add(location(entry, facts))
        entry.size?.takeIf { it > 0 }?.let { add(formatSize(it)) }
    }
    EntryRow(entry, style, parts.joinToString(" · "), wraps = false) {
        BadgePill(queuePill(entry.status))
    }
}

/** A row's file name over its detail line; a failed row's detail may wrap to a second line. */
@Composable
private fun EntryRow(
    entry: QueueEntry,
    lead: StatusBadge,
    detail: String,
    wraps: Boolean,
    trailing: @Composable () -> Unit = {},
) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = Metrics.cardPadding, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusLead(lead.icon ?: AppIcon.Sync, badgeColor(lead.kind), badgeBackground(lead.kind))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                basename(entry.path),
                color = tokens.textPrimary,
                fontSize = Metrics.fontLabel,
                maxLines = 1,
                overflow = TextOverflow.MiddleEllipsis,
            )
            Text(
                detail,
                color = tokens.textMuted,
                fontSize = Metrics.fontCaption,
                maxLines = if (wraps) 2 else 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        trailing()
    }
}

/** Nothing listed: everything has synced. */
@Composable
private fun Empty() {
    val tokens = LocalTokens.current
    SurfaceCard {
        Column(
            modifier = Modifier.fillMaxWidth().padding(vertical = 32.dp, horizontal = Metrics.cardPadding),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StatusGlyph(AppIcon.Check, StatusTone.Fine)
            Text(ContractCopy.queueEmpty, color = tokens.textPrimary, fontSize = Metrics.fontBody, fontWeight = FontWeight.Medium)
            Text(ContractCopy.syncDetailsEmptyBody, color = tokens.textMuted, fontSize = Metrics.fontLabel)
        }
    }
}

/** An upload's verb, or the one download style. */
private val QueueEntry.style: StatusBadge
    get() =
        when (val way = direction) {
            is QueueDirection.Upload -> queueVerb(way.event)
            QueueDirection.Download -> downloadVerb
        }

/** Where a row's file sits: its folder's name, then the directory inside it. */
private fun location(entry: QueueEntry, facts: SyncFacts): String = folderLocation(facts.nameOf(entry.folderId), dirname(entry.path))
