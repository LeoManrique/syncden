package app.syncden.ui.gates

import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import app.syncden.storage.AllFilesAccess
import app.syncden.ui.PhoneCopy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.ButtonKind
import app.syncden.ui.components.StatusGlyph
import app.syncden.ui.status.StatusTone

/**
 * Shows [content] only once All files access is allowed, and until then the
 * request for it. [content] is what starts the core, so the core never runs
 * without the grant (see [AllFilesAccess]).
 */
@Composable
fun AllFilesAccessGate(content: @Composable () -> Unit) {
    var granted by remember { mutableStateOf(AllFilesAccess.isGranted) }
    // Settings returns no result, and the user may allow it from Settings on
    // their own, so the grant is read again whenever the app comes back.
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        granted = AllFilesAccess.isGranted
    }
    if (granted) content() else AccessRequest()
}

/** The request: why the app needs the access, and the way to Android's page that allows it. */
@Composable
private fun AccessRequest() {
    val context = LocalContext.current
    GateFrame {
        GateCard {
            StatusGlyph(AppIcon.Folder, StatusTone.Warning, size = GATE_GLYPH)
            GateTitle(PhoneCopy.ALL_FILES_TITLE)
            GateBody(PhoneCopy.ALL_FILES_BODY)
            ActionButton(
                PhoneCopy.OPEN_SETTINGS,
                onClick = { AllFilesAccess.openSettings(context) },
                kind = ButtonKind.Primary,
                icon = AppIcon.External,
                modifier = Modifier.padding(top = 4.dp),
            )
        }
    }
}
