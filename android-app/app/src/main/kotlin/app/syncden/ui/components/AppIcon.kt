package app.syncden.ui.components

import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * One path of an icon: its SVG data, its own colour when it is never tinted,
 * and its stroke [width] on the 24-unit grid.
 */
internal class IconPath(
    val data: String,
    val color: Color? = null,
    val evenOdd: Boolean = false,
    val width: Float = 2f,
)

/** A circle as path data: SVG's `<circle>`, which a vector path has no element for. */
private fun circle(cx: Float, cy: Float, r: Float): String =
    "M${cx - r} ${cy}a$r $r 0 1 0 ${2 * r} 0a$r $r 0 1 0 ${-2 * r} 0"

/**
 * The app's icons, on a 24-unit grid. A stroked icon is drawn 2 units wide
 * with round caps and joins; a filled one is filled.
 */
enum class AppIcon(private val filled: Boolean, private vararg val paths: IconPath) {
    // A house.
    Home(
        false,
        IconPath("M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"),
        IconPath("M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"),
    ),

    // A pulse line.
    Activity(false, IconPath("M22 12h-4l-3 9L9 3l-3 9H2")),

    // A person in a filled circle.
    Account(
        true,
        IconPath(
            "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20Zm0 4a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7Zm0 14a7.98 7.98 0 0 1-6.16-2.9" +
                "C7.1 15.3 9.4 14.5 12 14.5s4.9.8 6.16 2.6A7.98 7.98 0 0 1 12 20Z",
            evenOdd = true,
        ),
    ),

    // A gear.
    Settings(
        false,
        IconPath(
            "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38" +
                "a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38" +
                "a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18" +
                "a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08" +
                "a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08" +
                "a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z",
        ),
        IconPath("M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6z"),
    ),

    // An open chevron: a row that opens a page.
    ChevronRight(false, IconPath("M9 6l6 6-6 6")),

    // An open chevron: back to the page underneath.
    ChevronLeft(false, IconPath("M15 6l-6 6 6 6")),

    // A door with an arrow leaving it.
    Logout(
        false,
        IconPath("M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"),
        IconPath("M16 17l5-5-5-5"),
        IconPath("M21 12H9"),
    ),

    // A tick: up to date.
    Check(false, IconPath("M20 6L9 17l-5-5", width = 2.5f)),

    // Two arrows chasing round: syncing, spun while files move.
    Sync(
        false,
        IconPath("M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"),
        IconPath("M3 3v5h5"),
        IconPath("M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"),
        IconPath("M16 16h5v5"),
    ),

    // A clock: changes waiting their turn.
    History(false, IconPath(circle(12f, 12f, 10f)), IconPath("M12 6v6l4 2")),

    // An exclamation mark in a circle.
    Alert(false, IconPath(circle(12f, 12f, 10f)), IconPath("M12 8v4M12 16h.01")),

    // An i in a circle: a folder watched by scans only.
    Info(false, IconPath(circle(12f, 12f, 10f)), IconPath("M12 16v-4"), IconPath("M12 8h.01")),

    // A question mark in a circle: how a list works.
    Help(
        false,
        IconPath(circle(12f, 12f, 10f)),
        IconPath("M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"),
        IconPath("M12 17h.01"),
    ),

    // Two bars.
    Pause(true, IconPath("M6 4h4v16H6V4zM14 4h4v16h-4V4z")),

    // A triangle: resume.
    Play(true, IconPath("M8 5v14l11-7z")),

    // A bin: clear a list.
    Trash(
        false,
        IconPath("M3 6h18"),
        IconPath("M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"),
        IconPath("M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"),
    ),

    // A cross: remove one item.
    X(false, IconPath("M18 6L6 18M6 6l12 12", width = 2.5f)),

    // A phone: an Android device.
    Phone(
        false,
        IconPath("M8.5 2h7A2.5 2.5 0 0 1 18 4.5v15a2.5 2.5 0 0 1-2.5 2.5h-7A2.5 2.5 0 0 1 6 19.5v-15A2.5 2.5 0 0 1 8.5 2z"),
        IconPath("M11 18h2"),
    ),

    // An arrow out of a box: opens in another app.
    External(
        false,
        IconPath("M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"),
        IconPath("M10 14l6-6M10 8h6v6"),
    ),

    // A power symbol: every folder stopped.
    Forbid(false, IconPath("M18.36 6.64a9 9 0 1 1-12.73 0M12 2v10")),

    // A cloud: the connection.
    Cloud(false, IconPath("M18 10h-1.26A8 8 0 1 0 9 20h9a5 5 0 0 0 0-10z")),

    // A filled folder.
    Folder(true, IconPath("M3 6a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6z")),

    // A closed folder: a tree's folder while it is folded.
    FolderClosed(true, IconPath("M2 6a2 2 0 0 1 2-2h5l2 2h5a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6z")),

    // An open folder: a tree's folder while it shows its children.
    FolderOpen(
        true,
        IconPath("M2 6a2 2 0 0 1 2-2h5l2 2h5a2 2 0 0 1 2 2v1H2V6z"),
        IconPath("M2 9h16v5a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9z", evenOdd = true),
    ),

    // A magnifier: a search field.
    Search(false, IconPath(circle(11f, 11f, 7f)), IconPath("M20 20l-4-4")),

    // A filled page with its top corner cut: a file.
    File(
        true,
        IconPath("M5 4a2 2 0 0 1 2-2h5.59a2 2 0 0 1 1.41.59l4.41 4.41a2 2 0 0 1 .59 1.41V20a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4z"),
    ),

    // A plus: add.
    Plus(false, IconPath("M12 5v14M5 12h14", width = 2.5f)),

    // A monitor: a device.
    Device(
        false,
        IconPath("M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"),
        IconPath("M8 21h8M12 17v4"),
    ),

    // A page with lines: the configuration file.
    ConfigFile(
        false,
        IconPath("M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"),
        IconPath("M14 2v6h6M16 13H8M16 17H8M10 9H8"),
    ),

    // A plus: a file created.
    Created(false, IconPath("M12 5v14M5 12h14", width = 2.5f)),

    // A pencil on a page: a file modified.
    Modified(
        false,
        IconPath("M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7", width = 2.5f),
        IconPath("M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z", width = 2.5f),
    ),

    // A bin: a file deleted.
    Deleted(
        false,
        IconPath(
            "M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2m3 0v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6h14z",
            width = 2.5f,
        ),
    ),

    // An arrow: a file renamed or moved.
    Renamed(false, IconPath("M5 12h14M12 5l7 7-7 7", width = 2.5f)),

    // An arrow down to a line: a download.
    Download(false, IconPath("M12 4v11M6 10l6 6 6-6"), IconPath("M4 20h16")),

    // A cross in a circle: a transfer that keeps failing.
    Failed(false, IconPath(circle(12f, 12f, 10f), width = 2.5f), IconPath("M15 9l-6 6M9 9l6 6", width = 2.5f)),

    // Google's mark in the branding guidelines' four fills; never recoloured.
    Google(
        true,
        IconPath(
            "M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92a5.06 5.06 0 0 1-2.2 3.32v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.1z",
            Color(0xFF4285F4),
        ),
        IconPath(
            "M12 23c2.97 0 5.46-.98 7.28-2.66l-3.57-2.77c-.98.66-2.23 1.06-3.71 1.06-2.86 0-5.29-1.93-6.16-4.53H2.18v2.84" +
                "C3.99 20.53 7.7 23 12 23z",
            Color(0xFF34A853),
        ),
        IconPath(
            "M5.84 14.09c-.22-.66-.35-1.36-.35-2.09s.13-1.43.35-2.09V7.07H2.18C1.43 8.55 1 10.22 1 12s.43 3.45 1.18 4.93" +
                "l2.85-2.22.81-.62z",
            Color(0xFFFBBC04),
        ),
        IconPath(
            "M12 5.38c1.62 0 3.06.56 4.21 1.64l3.15-3.15C17.45 2.09 14.97 1 12 1 7.7 1 3.99 3.47 2.18 7.07l3.66 2.84" +
                "c.87-2.6 3.3-4.53 6.16-4.53z",
            Color(0xFFE94235),
        ),
    ),
    ;

    /** Whether the icon keeps its own colours rather than taking a tint. */
    val multicolour: Boolean get() = paths.any { it.color != null }

    /** Built once, on first use. */
    val vector: ImageVector by lazy { build() }

    private fun build(): ImageVector {
        val builder = ImageVector.Builder(
            name = name,
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        )
        for (path in paths) {
            val paint = SolidColor(path.color ?: Color.Black)
            builder.addPath(
                pathData = addPathNodes(path.data),
                pathFillType = if (path.evenOdd) PathFillType.EvenOdd else PathFillType.NonZero,
                fill = if (filled) paint else null,
                stroke = if (filled) null else paint,
                strokeLineWidth = if (filled) 0f else path.width,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            )
        }
        return builder.build()
    }
}

/**
 * [icon] at [size] in [tint]. A multicolour icon (Google's mark) ignores the
 * tint. [contentDescription] is null where a label beside it already says
 * what it is.
 */
@Composable
fun AppIconView(
    icon: AppIcon,
    tint: Color,
    modifier: Modifier = Modifier,
    size: Dp = 20.dp,
    contentDescription: String? = null,
) {
    Icon(
        imageVector = icon.vector,
        contentDescription = contentDescription,
        modifier = modifier.size(size),
        tint = if (icon.multicolour) Color.Unspecified else tint,
    )
}
