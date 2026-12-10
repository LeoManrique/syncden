package app.syncden.ui.changes

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import app.syncden.contract.FileEventInfo
import app.syncden.ui.badgeBackground
import app.syncden.ui.badgeColor
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.StatusLead
import app.syncden.ui.components.SurfaceCard
import app.syncden.ui.components.folds
import app.syncden.ui.components.picks
import app.syncden.ui.formatTimeAgo
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics
import java.time.Instant

/**
 * How a change list names things and what it picks: [folderName] each
 * group's folder where the list shows every folder (`null` where it shows
 * one), [deviceName] the other device a group came from. [selection] is the
 * `event_id` of the change whose details show, [onSelect] picks one.
 */
class ChangeListContext(
    val folderName: ((String) -> String)?,
    val deviceName: (String) -> String,
    val selection: String?,
    val onSelect: (String) -> Unit,
)

/**
 * A card of change groups, one sentence each ("Modified 3 files"). A lone
 * change picks itself, showing its details; a group only unfolds into its
 * changes, each of which picks itself the same way. The picked one is
 * highlighted.
 */
@Composable
fun ChangeList(groups: List<ChangeGroup>, context: ChangeListContext, now: Instant) {
    SurfaceCard {
        groups.forEachIndexed { index, group ->
            if (index > 0) Hairline()
            key(group.id) { ChangeGroupRow(group, context, now) }
        }
    }
}

@Composable
private fun ChangeGroupRow(group: ChangeGroup, context: ChangeListContext, now: Instant) {
    val tokens = LocalTokens.current
    var expanded by rememberSaveable { mutableStateOf(false) }
    Column {
        GroupSummary(
            group = group,
            location = groupLocation(
                group,
                folderName = context.folderName?.invoke(group.folderId),
                deviceName = group.origin?.let(context.deviceName),
            ),
            expanded = expanded,
            now = now,
            modifier = if (group.isSingle) {
                val event = group.newest
                Modifier.picks(event.event_id == context.selection, tokens.accentSubtle) { context.onSelect(event.event_id) }
            } else {
                Modifier.folds(expanded) { expanded = !expanded }
            },
        )
        AnimatedVisibility(visible = expanded && !group.isSingle) {
            Column(Modifier.padding(bottom = 8.dp)) {
                for (event in group.events) {
                    key(event.event_id) {
                        ChangeDetail(event, selected = event.event_id == context.selection, now = now) { context.onSelect(event.event_id) }
                    }
                }
            }
        }
    }
}

/** The gap between a summary's parts. */
private val SUMMARY_GAP = 12.dp

/** A group's chevron, kept as a gap on a lone change's row so the times line up. */
private val CHEVRON_SIZE = 10.dp

/**
 * A detail line's end inset: the summary's padding, chevron and the gap
 * before it, so a line's time sits under its group's.
 */
private val DETAIL_END = Metrics.cardPadding + CHEVRON_SIZE + SUMMARY_GAP

/** The lead in the kind's colour, the sentence over where it happened, the time, and a group's chevron. */
@Composable
private fun GroupSummary(group: ChangeGroup, location: String, expanded: Boolean, now: Instant, modifier: Modifier) {
    val tokens = LocalTokens.current
    val badge = activityBadge(group.kind)
    val turn by animateFloatAsState(if (expanded) 90f else 0f, label = "chevron")
    Row(
        modifier = modifier.fillMaxWidth().padding(horizontal = Metrics.cardPadding, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(SUMMARY_GAP),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusLead(badge.icon ?: AppIcon.Modified, badgeColor(badge.kind), badgeBackground(badge.kind))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                buildAnnotatedString {
                    withStyle(SpanStyle(color = tokens.textSecondary)) { append(badge.label) }
                    append(" ")
                    withStyle(SpanStyle(color = tokens.textPrimary)) { append(group.subject) }
                },
                fontSize = Metrics.fontBody,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (location.isNotEmpty()) {
                Text(location, color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        Text(formatTimeAgo(group.newest.created_at, now), color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 1)
        AppIconView(
            AppIcon.ChevronRight,
            tint = tokens.textFaint,
            size = CHEVRON_SIZE,
            modifier = Modifier.graphicsLayer {
                rotationZ = turn
                alpha = if (group.isSingle) 0f else 1f
            },
        )
    }
}

/**
 * One change of an unfolded group: its glyph in the kind's colour, its full
 * path, and its own time, lined up under the group's: a file rewritten
 * several times has a line per write.
 */
@Composable
private fun ChangeDetail(event: FileEventInfo, selected: Boolean, now: Instant, onSelect: () -> Unit) {
    val tokens = LocalTokens.current
    val badge = activityBadge(event.event_type)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .picks(selected, tokens.accentSubtle, onSelect)
            .padding(start = 56.dp, end = DETAIL_END, top = 6.dp, bottom = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AppIconView(
            if (event.is_directory) AppIcon.Folder else badge.icon ?: AppIcon.Modified,
            tint = badgeColor(badge.kind),
            size = 11.dp,
            modifier = Modifier.width(12.dp),
        )
        Text(
            pathText(event),
            color = tokens.textSecondary,
            fontSize = Metrics.fontLabel,
            maxLines = 1,
            overflow = TextOverflow.MiddleEllipsis,
            modifier = Modifier.weight(1f),
        )
        Text(formatTimeAgo(event.created_at, now), color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 1)
    }
}
