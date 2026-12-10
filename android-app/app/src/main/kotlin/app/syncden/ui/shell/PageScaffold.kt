package app.syncden.ui.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.syncden.ui.PhoneCopy
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.AppIconView
import app.syncden.ui.components.BannerKind
import app.syncden.ui.components.InlineBanner
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/** Where a pushed page's back link leads: the page underneath, by its title. */
class Back(val label: String, val onClick: () -> Unit)

/**
 * The slim notice of an app-wide issue, shown at the top of a page away
 * from Home's card: [onShow] leads back to the card.
 */
class Notice(val kind: BannerKind, val icon: AppIcon, val message: String, val onShow: () -> Unit)

/** The notice the shell hands its pages; `null` where none shows. */
val LocalNotice = compositionLocalOf<Notice?> { null }

/**
 * The frame of every page. A tab's root (no [back]) shows [title] large; a
 * pushed page shows "‹ {back.label}" in the accent and [title] centred.
 * [actions] sit at the bar's end. [content] fills the rest in a column with
 * the page padding, under the shell's notice when there is one; a page that
 * scrolls brings its own scrolling.
 */
@Composable
fun PageScaffold(
    title: String,
    back: Back? = null,
    actions: @Composable RowScope.() -> Unit = {},
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = LocalTokens.current
    Column(Modifier.fillMaxSize().background(tokens.bgPrimary)) {
        val barInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)
        Box(Modifier.windowInsetsPadding(barInsets)) {
            if (back == null) RootBar(title, actions) else PushedBar(title, back, actions)
        }
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))
                .padding(horizontal = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
        ) {
            LocalNotice.current?.let { NoticeStrip(it) }
            content()
        }
    }
}

@Composable
private fun NoticeStrip(notice: Notice) {
    val tokens = LocalTokens.current
    InlineBanner(notice.kind, notice.icon, notice.message) {
        Text(
            PhoneCopy.SHOW,
            color = tokens.accentPrimary,
            fontSize = Metrics.fontLabel,
            fontWeight = FontWeight.Medium,
            modifier = Modifier
                .minimumInteractiveComponentSize()
                .clickable(role = Role.Button, onClick = notice.onShow)
                .padding(horizontal = 10.dp, vertical = 12.dp),
        )
    }
}

@Composable
private fun RootBar(title: String, actions: @Composable RowScope.() -> Unit) {
    val tokens = LocalTokens.current
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = Metrics.pagePadding),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, color = tokens.textPrimary, fontSize = Metrics.fontLargeTitle, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.weight(1f))
        actions()
    }
}

/** The room a pushed page's bar keeps at each side for the back link and the actions; the title gets the middle. */
private val BAR_SIDE = 120.dp

@Composable
private fun PushedBar(title: String, back: Back, actions: @Composable RowScope.() -> Unit) {
    val tokens = LocalTokens.current
    Box(Modifier.fillMaxWidth().heightIn(min = 52.dp)) {
        Text(
            title,
            color = tokens.textPrimary,
            fontSize = Metrics.fontTitle,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.MiddleEllipsis,
            modifier = Modifier.align(Alignment.Center).padding(horizontal = BAR_SIDE),
        )
        Row(
            modifier = Modifier
                .align(Alignment.CenterStart)
                .widthIn(max = BAR_SIDE)
                .minimumInteractiveComponentSize()
                .clickable(role = Role.Button, onClick = back.onClick)
                .padding(start = Metrics.pagePadding, end = 4.dp, top = 12.dp, bottom = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppIconView(AppIcon.ChevronLeft, tint = tokens.accentPrimary, size = 18.dp)
            Text(back.label, color = tokens.accentPrimary, fontSize = Metrics.fontBody, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Row(
            modifier = Modifier.align(Alignment.CenterEnd).padding(end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            content = actions,
        )
    }
}
