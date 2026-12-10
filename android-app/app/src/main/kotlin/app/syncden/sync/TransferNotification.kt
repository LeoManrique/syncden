package app.syncden.sync

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import app.syncden.MainActivity
import app.syncden.R

/**
 * The notification a foreground service must show while it runs: quiet, and
 * a tap brings the app forward. Swiping it away hides it and leaves the
 * service running. Android holds it back for its first seconds, so a short
 * burst of sync shows nothing.
 */
object TransferNotification {
    /** The one notification of the transfer service. */
    const val ID = 1

    private const val CHANNEL_ID = "transfers"

    /**
     * Create the channel the notification posts to; creating it again
     * changes nothing the user set. Called on every process start.
     */
    fun createChannel(context: Context) {
        val channel = NotificationChannel(CHANNEL_ID, "Background sync", NotificationManager.IMPORTANCE_LOW)
        channel.description = "Shown while files keep syncing with the app closed."
        context.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }

    fun build(context: Context): Notification {
        // The launcher's own intent: it matches the task's root, so a tap
        // brings the running app forward instead of opening a second screen
        // stack over it.
        val launch = Intent(Intent.ACTION_MAIN)
            .addCategory(Intent.CATEGORY_LAUNCHER)
            .setClass(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED)
        val open = PendingIntent.getActivity(context, 0, launch, PendingIntent.FLAG_IMMUTABLE)
        return NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_sync)
            .setContentTitle("Syncing files")
            .setContentText("Syncden finishes the transfers in hand, then stops.")
            .setContentIntent(open)
            .setOngoing(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .build()
    }
}
