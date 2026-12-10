package app.syncden.ui.settings

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.core.net.toUri

/**
 * Whether Android may hold background sync back to save battery. Left
 * optimized, Doze stretches the periodic sync to its maintenance windows;
 * exempt, it runs on its own cadence. The user grants it in a system
 * dialog, and can take it back in the app's battery settings.
 */
object BatteryOptimization {
    fun isExempt(context: Context): Boolean =
        context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)

    /** The system dialog that asks to exempt this app. */
    fun requestExemption(context: Context): Intent =
        Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, packageUri(context))

    /** This app's page in the system settings, where its battery use and, on Xiaomi, its Autostart are set. */
    fun appDetails(context: Context): Intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri(context))

    private fun packageUri(context: Context): Uri = "package:${context.packageName}".toUri()

    /**
     * Xiaomi's HyperOS (and MIUI before it) also stops apps without
     * Autostart from running in the background, whatever the battery
     * setting says; Redmi and POCO phones report Xiaomi as their maker.
     */
    val needsAutostart: Boolean get() = Build.MANUFACTURER.equals("Xiaomi", ignoreCase = true)
}
