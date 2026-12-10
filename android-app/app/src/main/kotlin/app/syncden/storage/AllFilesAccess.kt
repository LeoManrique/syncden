package app.syncden.storage

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.Settings

/**
 * All files access, which the core needs before it may run: without it Android
 * silently hides other apps' files from a listing, and a scan would read them
 * as deleted. Revoking it kills the process; granting takes effect at once.
 */
object AllFilesAccess {
    /** Whether the user has allowed it. Cheap enough to read on every resume. */
    val isGranted: Boolean
        get() = Environment.isExternalStorageManager()

    /**
     * Open the settings screen where the user allows it: this app's own page,
     * else the list of every app's, else the app's details. Settings reports
     * no result, so the caller reads [isGranted] again when the app resumes.
     */
    fun openSettings(context: Context) {
        val app = Uri.fromParts("package", context.packageName, null)
        val screens = listOf(
            Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, app),
            Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION),
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app),
        )
        for (screen in screens) {
            try {
                context.startActivity(screen)
                return
            } catch (e: ActivityNotFoundException) {
                // Some builds of Settings lack the screen; try the next one.
            }
        }
    }
}

/** The core was asked to start while All files access is not allowed. */
class AllFilesAccessMissingException :
    IllegalStateException("All files access is not allowed, so sync cannot start.")
