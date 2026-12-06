package io.github.secretarrow.walletrecovery.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import io.github.secretarrow.walletrecovery.MainActivity
import io.github.secretarrow.walletrecovery.R
import io.github.secretarrow.walletrecovery.engine.EngineStatus
import io.github.secretarrow.walletrecovery.util.Formatters

/** Builds every notification of the app and owns the channel ids / ids. */
class NotificationHelper(private val context: Context) {

    private val notificationManager: NotificationManager =
        context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

    init {
        createChannels()
    }

    fun createChannels() {
        val progress = NotificationChannel(
            CHANNEL_PROGRESS,
            context.getString(R.string.channel_progress_name),
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = context.getString(R.string.channel_progress_description)
            setShowBadge(false)
        }
        val result = NotificationChannel(
            CHANNEL_RESULT,
            context.getString(R.string.channel_result_name),
            NotificationManager.IMPORTANCE_HIGH
        ).apply {
            description = context.getString(R.string.channel_result_description)
        }
        notificationManager.createNotificationChannel(progress)
        notificationManager.createNotificationChannel(result)
    }

    /** Ongoing progress notification shown while the engine service runs. */
    fun progressNotification(status: EngineStatus, paused: Boolean): Notification {
        val stateLabel = context.getString(
            if (paused) R.string.notif_paused_state else R.string.notif_running_state
        )
        val contentText = context.getString(
            R.string.notif_progress_content,
            stateLabel,
            Formatters.formatRate(status.ratePerSec),
            Formatters.formatPercent(status.progress)
        )
        val toggleTitle = context.getString(
            if (paused) R.string.action_resume else R.string.action_pause
        )
        val toggleIntent = EngineService.controlPendingIntent(
            context,
            if (paused) EngineService.ACTION_RESUME else EngineService.ACTION_PAUSE
        )
        val stopIntent = EngineService.controlPendingIntent(context, EngineService.ACTION_STOP)
        val progressPercent = (status.progress.coerceIn(0.0, 1.0) * PROGRESS_SCALE).toInt()

        return NotificationCompat.Builder(context, CHANNEL_PROGRESS)
            .setSmallIcon(R.drawable.ic_stat_recovery)
            .setContentTitle(context.getString(R.string.notif_progress_title))
            .setContentText(contentText)
            .setProgress(PROGRESS_SCALE, progressPercent, false)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(mainActivityIntent())
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .addAction(0, toggleTitle, toggleIntent)
            .addAction(0, context.getString(R.string.action_stop), stopIntent)
            .build()
    }

    /** High-priority notification posted when a password is found. */
    fun foundNotification(password: String, filePath: String): Notification =
        NotificationCompat.Builder(context, CHANNEL_RESULT)
            .setSmallIcon(R.drawable.ic_stat_recovery)
            .setContentTitle(context.getString(R.string.notif_found_title))
            .setContentText(context.getString(R.string.notif_found_text))
            .setStyle(NotificationCompat.BigTextStyle().bigText(password))
            .setSubText(filePath)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .setAutoCancel(true)
            .setContentIntent(mainActivityIntent())
            .build()

    /** High-priority notification posted when the search space is exhausted. */
    fun exhaustedNotification(): Notification =
        NotificationCompat.Builder(context, CHANNEL_RESULT)
            .setSmallIcon(R.drawable.ic_stat_recovery)
            .setContentTitle(context.getString(R.string.notif_exhausted_title))
            .setContentText(context.getString(R.string.notif_exhausted_text))
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .setAutoCancel(true)
            .setContentIntent(mainActivityIntent())
            .build()

    /** Updates the ongoing progress notification without re-alerting. */
    fun showProgress(notification: Notification) {
        notificationManager.notify(PROGRESS_NOTIFICATION_ID, notification)
    }

    /** Posts a result notification (found / exhausted). */
    fun showResult(notification: Notification) {
        notificationManager.notify(RESULT_NOTIFICATION_ID, notification)
    }

    private fun mainActivityIntent(): PendingIntent = PendingIntent.getActivity(
        context,
        MAIN_ACTIVITY_REQUEST_CODE,
        Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    )

    companion object {
        const val CHANNEL_PROGRESS = "recovery"
        const val CHANNEL_RESULT = "result"
        const val PROGRESS_NOTIFICATION_ID = 1001
        const val RESULT_NOTIFICATION_ID = 1002
        private const val MAIN_ACTIVITY_REQUEST_CODE = 1
        private const val PROGRESS_SCALE = 10_000
    }
}
