package app.syncden.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.Color

/**
 * The app's dark or light palette, following the system setting. Screens
 * read [LocalTokens]; Material's own widgets get a colour scheme mapped from
 * the same tokens. Text and icons with no colour of their own take the
 * primary text colour.
 */
@Composable
fun SyncdenTheme(content: @Composable () -> Unit) {
    val tokens = if (isSystemInDarkTheme()) Tokens.Dark else Tokens.Light
    CompositionLocalProvider(LocalTokens provides tokens) {
        MaterialTheme(colorScheme = colorScheme(tokens)) {
            CompositionLocalProvider(LocalContentColor provides tokens.textPrimary, content = content)
        }
    }
}

private fun colorScheme(tokens: Tokens): ColorScheme {
    val base = if (tokens.isDark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = tokens.accentPrimary,
        onPrimary = tokens.bgPrimary,
        primaryContainer = tokens.accentSubtle,
        onPrimaryContainer = tokens.accentPrimary,
        secondary = tokens.textSecondary,
        onSecondary = tokens.bgPrimary,
        tertiary = tokens.statusWarning,
        onTertiary = tokens.bgPrimary,
        background = tokens.bgPrimary,
        onBackground = tokens.textPrimary,
        surface = tokens.bgPrimary,
        onSurface = tokens.textPrimary,
        surfaceVariant = tokens.bgSecondary,
        onSurfaceVariant = tokens.textSecondary,
        surfaceContainerLowest = tokens.bgPrimary,
        surfaceContainerLow = tokens.bgSecondary,
        surfaceContainer = tokens.bgSecondary,
        surfaceContainerHigh = tokens.bgSecondary,
        surfaceContainerHighest = tokens.bgElevated,
        surfaceTint = Color.Transparent,
        outline = tokens.surfaceBorderStrong,
        outlineVariant = tokens.surfaceBorder,
        error = tokens.statusError,
        onError = Color.White,
        errorContainer = tokens.statusErrorBg,
        onErrorContainer = tokens.statusError,
    )
}
