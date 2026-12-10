package app.syncden.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.StatusPill
import app.syncden.ui.theme.LocalTokens

/**
 * How a status reads, in the status colours: [Accent] the
 * accent (an upload moving, a folder syncing), [Info] the info blue (a
 * rename), [Download] the purple a download moves in.
 */
enum class BadgeKind { Success, Warning, Error, Accent, Info, Download, Neutral }

/**
 * A status label and how it reads: a queue pill, a row's verb. [icon] is the
 * glyph a row's lead shows for it, where it has one.
 */
data class StatusBadge(val label: String, val kind: BadgeKind, val icon: AppIcon? = null)

/** [badge]'s label as a pill, in its kind's colours. */
@Composable
fun BadgePill(badge: StatusBadge) {
    StatusPill(badge.label, badgeColor(badge.kind), badgeBackground(badge.kind))
}

@Composable
fun badgeColor(kind: BadgeKind): Color {
    val tokens = LocalTokens.current
    return when (kind) {
        BadgeKind.Success -> tokens.statusSuccess
        BadgeKind.Warning -> tokens.statusWarning
        BadgeKind.Error -> tokens.statusError
        BadgeKind.Accent -> tokens.accentPrimary
        BadgeKind.Info -> tokens.statusInfo
        BadgeKind.Download -> tokens.statusPurple
        BadgeKind.Neutral -> tokens.textMuted
    }
}

/** The tinted background behind a [kind]'s colour: a pill's, a row lead's. */
@Composable
fun badgeBackground(kind: BadgeKind): Color {
    val tokens = LocalTokens.current
    return when (kind) {
        BadgeKind.Success -> tokens.statusSuccessBg
        BadgeKind.Warning -> tokens.statusWarningBg
        BadgeKind.Error -> tokens.statusErrorBg
        BadgeKind.Accent -> tokens.accentSubtle
        BadgeKind.Info -> tokens.statusInfoBg
        BadgeKind.Download -> tokens.statusPurpleBg
        BadgeKind.Neutral -> tokens.surfaceBorder
    }
}
