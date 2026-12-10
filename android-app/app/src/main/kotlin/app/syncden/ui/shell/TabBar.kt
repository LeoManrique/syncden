package app.syncden.ui.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.syncden.ui.PhoneCopy
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.toneColor
import app.syncden.ui.status.StatusTone
import app.syncden.ui.theme.LocalTokens

/**
 * The bottom tabs: each its icon over its name, the current one in the
 * accent, Home's with a dot in [homeDot]'s colour beside its icon while
 * something moves or needs the user, which a screen reader reads with the
 * tab's name. It sits over the system's navigation bar, padded clear of it.
 */
@Composable
fun TabBar(current: Tab, homeDot: StatusTone?, onSelect: (Tab) -> Unit, modifier: Modifier = Modifier) {
    val tokens = LocalTokens.current
    Column(modifier.fillMaxWidth().background(tokens.bgSecondary)) {
        HorizontalDivider(thickness = 1.dp, color = tokens.surfaceBorder)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.navigationBars.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))
                .selectableGroup(),
        ) {
            for (tab in Tab.entries) {
                val selected = tab == current
                val color = if (selected) tokens.accentPrimary else tokens.textMuted
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .selectable(selected = selected, role = Role.Tab, onClick = { onSelect(tab) })
                        .padding(top = 8.dp, bottom = 10.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    Box {
                        AppIconView(tab.icon, tint = color, size = 22.dp)
                        if (tab == Tab.Home && homeDot != null) {
                            Box(
                                Modifier
                                    .align(Alignment.TopEnd)
                                    .offset(x = 4.dp, y = (-1).dp)
                                    .size(8.dp)
                                    .clip(CircleShape)
                                    .background(toneColor(homeDot))
                                    .semantics { dotDescription(homeDot)?.let { contentDescription = it } },
                            )
                        }
                    }
                    Text(tab.title, color = color, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                }
            }
        }
    }
}

/** The dot's words; the calm tones never light it. */
private fun dotDescription(tone: StatusTone): String? =
    when (tone) {
        StatusTone.Error -> PhoneCopy.DOT_ERROR
        StatusTone.Warning -> PhoneCopy.DOT_WARNING
        StatusTone.Busy -> PhoneCopy.DOT_BUSY
        StatusTone.Fine, StatusTone.Quiet -> null
    }
