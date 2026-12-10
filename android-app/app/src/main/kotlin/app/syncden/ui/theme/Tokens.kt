package app.syncden.ui.theme

import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt

/**
 * The design tokens for one theme. Screens read these, never raw colours, so
 * every client shares one palette.
 */
data class Tokens(
    val bgPrimary: Color,
    val bgSecondary: Color,
    val bgElevated: Color,
    val surfaceBorder: Color,
    val surfaceBorderStrong: Color,
    val surfaceHover: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val textMuted: Color,
    val textFaint: Color,
    val accentPrimary: Color,
    val accentGlow: Color,
    val accentSubtle: Color,
    val statusSuccess: Color,
    val statusSuccessBg: Color,
    val statusWarning: Color,
    val statusWarningBg: Color,
    val statusError: Color,
    val statusErrorBg: Color,
    val statusInfo: Color,
    val statusInfoBg: Color,
    val statusPurple: Color,
    val statusPurpleBg: Color,
    /** Whether this is a dark palette: Material's base colour scheme follows it. */
    val isDark: Boolean,
) {
    companion object {
        val Dark = Tokens(
            bgPrimary = hex(0x1e1e1e),
            bgSecondary = hex(0x252525),
            bgElevated = hex(0x3a3a3c),
            surfaceBorder = rgba(255, 255, 255, 0.1f),
            surfaceBorderStrong = rgba(255, 255, 255, 0.18f),
            surfaceHover = rgba(255, 255, 255, 0.06f),
            textPrimary = hex(0xffffff),
            textSecondary = rgba(255, 255, 255, 0.65f),
            textMuted = rgba(255, 255, 255, 0.48f),
            textFaint = rgba(255, 255, 255, 0.32f),
            accentPrimary = hex(0x0a84ff),
            accentGlow = rgba(10, 132, 255, 0.18f),
            accentSubtle = rgba(10, 132, 255, 0.14f),
            statusSuccess = hex(0x22c55e),
            statusSuccessBg = rgba(34, 197, 94, 0.14f),
            statusWarning = hex(0xf59e0b),
            statusWarningBg = rgba(245, 158, 11, 0.14f),
            statusError = hex(0xef4444),
            statusErrorBg = rgba(239, 68, 68, 0.14f),
            statusInfo = hex(0x3b82f6),
            statusInfoBg = rgba(59, 130, 246, 0.14f),
            statusPurple = hex(0xa855f7),
            statusPurpleBg = rgba(168, 85, 247, 0.14f),
            isDark = true,
        )

        val Light = Tokens(
            bgPrimary = hex(0xffffff),
            bgSecondary = hex(0xf5f5f7),
            bgElevated = hex(0xffffff),
            surfaceBorder = rgba(0, 0, 0, 0.1f),
            surfaceBorderStrong = rgba(0, 0, 0, 0.18f),
            surfaceHover = rgba(0, 0, 0, 0.04f),
            textPrimary = hex(0x1d1d1f),
            textSecondary = rgba(0, 0, 0, 0.62f),
            textMuted = rgba(0, 0, 0, 0.45f),
            textFaint = rgba(0, 0, 0, 0.3f),
            accentPrimary = hex(0x007aff),
            accentGlow = rgba(0, 122, 255, 0.15f),
            accentSubtle = rgba(0, 122, 255, 0.08f),
            statusSuccess = hex(0x16a34a),
            statusSuccessBg = rgba(22, 163, 74, 0.1f),
            statusWarning = hex(0xd97706),
            statusWarningBg = rgba(217, 119, 6, 0.1f),
            statusError = hex(0xdc2626),
            statusErrorBg = rgba(220, 38, 38, 0.1f),
            statusInfo = hex(0x2563eb),
            statusInfoBg = rgba(37, 99, 235, 0.1f),
            statusPurple = hex(0x9333ea),
            statusPurpleBg = rgba(147, 51, 234, 0.1f),
            isDark = false,
        )
    }
}

/** The active tokens, set once by `SyncdenTheme`. */
val LocalTokens = staticCompositionLocalOf { Tokens.Dark }

/**
 * Sizes shared by every screen: the corner radii and a type scale sized for
 * a phone read at arm's length.
 */
object Metrics {
    val radiusCard = 14.dp
    val radiusBanner = 12.dp
    val radiusControl = 8.dp

    /** A tab root's large title. */
    val fontLargeTitle = 26.sp

    /** A pushed page's title and a card's headline. */
    val fontTitle = 17.sp
    val fontBody = 15.sp
    val fontLabel = 13.sp
    val fontCaption = 12.sp

    /** Space from the screen's edges, and between a page's cards. */
    val pagePadding = 16.dp
    val stackSpacing = 12.dp

    /** Space inside a card. */
    val cardPadding = 16.dp
}

private fun hex(rgb: Int): Color = Color(0xFF000000 or rgb.toLong())

private fun rgba(red: Int, green: Int, blue: Int, alpha: Float): Color =
    Color(red, green, blue, (alpha * 255).roundToInt())
