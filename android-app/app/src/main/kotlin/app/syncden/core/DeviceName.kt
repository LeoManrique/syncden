package app.syncden.core

import android.content.ContentResolver
import android.os.Build
import android.provider.Settings

/**
 * What other devices call this phone: the name it registers under and the
 * label of its conflict copies. The phone's hostname can't be used, because
 * it is "localhost" on every Android phone.
 */
object DeviceName {
    /**
     * The name the user gave the phone in Settings > About phone, else its
     * maker and model. Reading it needs no permission; it is re-read on every
     * core start, so a rename takes effect on the next one.
     */
    fun read(resolver: ContentResolver): String {
        val named =
            try {
                Settings.Global.getString(resolver, Settings.Global.DEVICE_NAME)
            } catch (e: SecurityException) {
                // A public key every app may read; kept for builds that restrict it anyway.
                null
            }
        return named?.trim()?.takeIf { it.isNotEmpty() } ?: model()
    }

    /** "Xiaomi 25010PN30G", without the maker twice when the model already names it. */
    private fun model(): String {
        val maker = Build.MANUFACTURER.trim()
        val model = Build.MODEL.trim()
        return if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model"
    }
}
