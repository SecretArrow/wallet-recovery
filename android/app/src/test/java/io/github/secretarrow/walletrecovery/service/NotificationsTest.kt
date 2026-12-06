package io.github.secretarrow.walletrecovery.service

import android.app.Notification
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import io.github.secretarrow.walletrecovery.R
import io.github.secretarrow.walletrecovery.engine.EngineStatus
import io.github.secretarrow.walletrecovery.engine.testStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NotificationsTest {

    private lateinit var context: Context

    @Before
    fun setUp() {
        context = ApplicationProvider.getApplicationContext()
    }

    @Test
    fun progressNotificationShowsRatePauseAndStopActions() {
        val helper = NotificationHelper(context)
        val status = testStatus(
            state = EngineStatus.STATE_RUNNING,
            tried = 100L,
            ratePerSec = 45_000.0,
            progress = 0.0042
        )

        val notification = helper.progressNotification(status, paused = false)

        val text = notification.extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()
        assertNotNull(text)
        assertTrue("content text should contain the rate, was: $text", text!!.contains("45.0k/s"))
        assertTrue("content text should contain the percent, was: $text", text.contains("0.42%"))

        val titles = actionTitles(notification)
        assertEquals(
            listOf(
                context.getString(R.string.action_pause),
                context.getString(R.string.action_stop)
            ),
            titles
        )
    }

    @Test
    fun pausedProgressNotificationShowsResumeAction() {
        val helper = NotificationHelper(context)
        val notification = helper.progressNotification(
            testStatus(state = EngineStatus.STATE_PAUSED),
            paused = true
        )

        val titles = actionTitles(notification)
        assertEquals(2, titles.size)
        assertEquals(context.getString(R.string.action_resume), titles.first())
        assertEquals(context.getString(R.string.action_stop), titles.last())
    }

    @Test
    fun foundNotificationUsesResultChannel() {
        val helper = NotificationHelper(context)
        val notification = helper.foundNotification("s3cr3t", "/tmp/password.txt")
        assertEquals(NotificationHelper.CHANNEL_RESULT, channelIdOf(notification))
    }

    @Test
    fun exhaustedNotificationUsesResultChannel() {
        val helper = NotificationHelper(context)
        val notification = helper.exhaustedNotification()
        assertEquals(NotificationHelper.CHANNEL_RESULT, channelIdOf(notification))
    }

    // --- Reflection helpers -------------------------------------------------
    // Notification actions and the channel id are not exposed through the
    // public SDK, so they are read reflectively. Robolectric runs the real
    // framework classes, where these members always exist. When a public
    // getter is available (getChannelId on newer APIs) it is preferred.

    private fun actionTitles(notification: Notification): List<String> {
        val actions = reflectiveArrayField(notification, "actions") ?: return emptyList()
        return actions.mapNotNull { action -> reflectiveFieldValue(action, "title") as? String }
    }

    private fun channelIdOf(notification: Notification): String? {
        val viaGetter = try {
            Notification::class.java.getMethod("getChannelId").invoke(notification) as? String
        } catch (e: ReflectiveOperationException) {
            null
        }
        if (viaGetter != null) return viaGetter
        return reflectiveFieldValue(notification, "mChannelId") as? String
    }

    private fun reflectiveArrayField(target: Any, fieldName: String): Array<Any?>? = try {
        @Suppress("UNCHECKED_CAST")
        accessibleField(target.javaClass, fieldName).get(target) as? Array<Any?>
    } catch (e: ReflectiveOperationException) {
        null
    }

    private fun reflectiveFieldValue(target: Any?, fieldName: String): Any? {
        if (target == null) return null
        return try {
            accessibleField(target.javaClass, fieldName).get(target)
        } catch (e: ReflectiveOperationException) {
            null
        }
    }

    private fun accessibleField(cls: Class<*>, fieldName: String): java.lang.reflect.Field =
        try {
            cls.getField(fieldName)
        } catch (e: NoSuchFieldException) {
            cls.getDeclaredField(fieldName).apply { isAccessible = true }
        }
}
