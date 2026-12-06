package io.github.secretarrow.walletrecovery.service

import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.ServiceInfo
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import io.github.secretarrow.walletrecovery.engine.EngineApi
import io.github.secretarrow.walletrecovery.engine.EngineConfig
import io.github.secretarrow.walletrecovery.engine.EngineStatus
import io.github.secretarrow.walletrecovery.engine.JniEngineApi
import io.github.secretarrow.walletrecovery.util.PasswordFile

/**
 * Foreground service that owns the [EngineApi] instance, polls
 * [EngineApi.status] every 500 ms on a background thread and publishes the
 * result on [EngineBus]. No wake locks are acquired: the foreground service
 * alone keeps the process alive while the user actively wants it.
 */
class EngineService : Service() {

    private lateinit var api: EngineApi
    private lateinit var notificationHelper: NotificationHelper
    private val mainHandler = Handler(Looper.getMainLooper())
    private val prefs: SharedPreferences by lazy {
        getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    }

    @Volatile private var pollThread: Thread? = null
    @Volatile private var stopPolling = false
    @Volatile private var engineCreated = false
    @Volatile private var lastStatus: EngineStatus? = null
    @Volatile private var lastNotificationUpdateMs = 0L
    @Volatile private var notifiedFound = false
    @Volatile private var notifiedExhausted = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        api = engineFactory()
        notificationHelper = NotificationHelper(this)
        EngineBus.serviceRunning.value = true
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Enter the foreground state FIRST so the foreground-service contract
        // is satisfied before any action is handled.
        ServiceCompat.startForeground(
            this,
            NotificationHelper.PROGRESS_NOTIFICATION_ID,
            notificationHelper.progressNotification(
                lastStatus ?: EngineStatus.fallback(),
                paused = lastStatus?.state == EngineStatus.STATE_PAUSED
            ),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
        )

        when (intent?.action) {
            ACTION_PAUSE -> api.pause()
            ACTION_RESUME -> api.resume()
            ACTION_STOP -> handleStop()
            else -> handleStart() // ACTION_START, or a START_STICKY restart with a null intent
        }
        return START_STICKY
    }

    override fun onDestroy() {
        stopPolling = true
        pollThread?.interrupt()
        pollThread = null
        if (engineCreated) {
            runCatching { api.stop() }
            runCatching { api.destroy() }
            engineCreated = false
        }
        EngineBus.serviceRunning.value = false
        super.onDestroy()
    }

    /**
     * Creates the engine from the persisted config (engineCreate automatically
     * resumes an existing checkpoint when fingerprint + config match) and
     * starts the search + poll loop. Used both for explicit starts and for
     * START_STICKY restarts after the process was killed.
     */
    private fun handleStart() {
        val configJson = prefs.getString(KEY_CONFIG_JSON, null)
        if (configJson == null) {
            // Nothing configured: nothing to run.
            stopEverything()
            return
        }
        if (!engineCreated) {
            val config = EngineConfig.fromJson(configJson)
            if (config == null || !api.create(config).ok) {
                stopEverything()
                return
            }
            engineCreated = true
        }
        api.start()
        startPolling()
    }

    private fun handleStop() {
        api.stop()
        if (engineCreated) {
            val finalStatus = runCatching { api.status() }.getOrNull()
            if (finalStatus != null) {
                lastStatus = finalStatus
                EngineBus.status.value = finalStatus
            }
        }
        api.destroy()
        engineCreated = false
        stopEverything()
    }

    private fun stopEverything() {
        stopPolling = true
        pollThread?.interrupt()
        pollThread = null
        EngineBus.serviceRunning.value = false
        mainHandler.removeCallbacksAndMessages(null)
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun startPolling() {
        if (pollThread != null) return
        stopPolling = false
        notifiedFound = false
        notifiedExhausted = false
        val thread = Thread(::pollLoop, POLL_THREAD_NAME)
        thread.isDaemon = true
        pollThread = thread
        thread.start()
    }

    private fun pollLoop() {
        while (!stopPolling) {
            try {
                pollOnce()
                Thread.sleep(POLL_INTERVAL_MS)
            } catch (e: InterruptedException) {
                Thread.currentThread().interrupt()
                break
            } catch (t: Throwable) {
                // A single polling error must never kill the service loop.
            }
        }
    }

    private fun pollOnce() {
        val status = api.status()
        lastStatus = status
        EngineBus.status.value = status

        val now = SystemClock.elapsedRealtime()
        if (now - lastNotificationUpdateMs >= NOTIFICATION_UPDATE_INTERVAL_MS) {
            lastNotificationUpdateMs = now
            val paused = status.state == EngineStatus.STATE_PAUSED
            val notification = notificationHelper.progressNotification(status, paused)
            mainHandler.post {
                if (!stopPolling) {
                    notificationHelper.showProgress(notification)
                }
            }
        }

        when (status.state) {
            EngineStatus.STATE_FOUND -> if (!notifiedFound) {
                notifiedFound = true
                onFound(status)
            }
            EngineStatus.STATE_EXHAUSTED -> if (!notifiedExhausted) {
                notifiedExhausted = true
                onExhausted()
            }
        }
    }

    private fun onFound(status: EngineStatus) {
        val password = status.foundPassword ?: return
        val file = try {
            PasswordFile.writePasswordFile(this, status)
        } catch (t: Throwable) {
            null
        }
        val notification = notificationHelper.foundNotification(password, file?.absolutePath ?: "")
        mainHandler.post { notificationHelper.showResult(notification) }
    }

    private fun onExhausted() {
        val notification = notificationHelper.exhaustedNotification()
        mainHandler.post { notificationHelper.showResult(notification) }
    }

    companion object {
        const val ACTION_START = "io.github.secretarrow.walletrecovery.action.START"
        const val ACTION_PAUSE = "io.github.secretarrow.walletrecovery.action.PAUSE"
        const val ACTION_RESUME = "io.github.secretarrow.walletrecovery.action.RESUME"
        const val ACTION_STOP = "io.github.secretarrow.walletrecovery.action.STOP"

        /** Shared preferences holding the last started configuration. */
        const val PREFS_NAME = "wr_config"
        const val KEY_CONFIG_JSON = "config_json"
        const val KEY_WALLET_PATH = "wallet_path"

        private const val POLL_INTERVAL_MS = 500L
        private const val NOTIFICATION_UPDATE_INTERVAL_MS = 1_000L
        private const val POLL_THREAD_NAME = "wr-engine-poll"

        /** Injectable so unit tests can swap in a fake engine implementation. */
        @Volatile
        var engineFactory: () -> EngineApi = { JniEngineApi() }

        /** Starts the foreground service with a fresh Start command. */
        fun start(context: Context) {
            ContextCompat.startForegroundService(
                context,
                Intent(context, EngineService::class.java).setAction(ACTION_START)
            )
        }

        /** Sends a control action to an already running service. */
        fun ctl(context: Context, action: String) {
            context.startService(Intent(context, EngineService::class.java).setAction(action))
        }

        /** PendingIntent used by notification action buttons. */
        fun controlPendingIntent(context: Context, action: String): PendingIntent =
            PendingIntent.getService(
                context,
                actionRequestCode(action),
                Intent(context, EngineService::class.java).setAction(action),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )

        private fun actionRequestCode(action: String): Int = when (action) {
            ACTION_PAUSE -> 11
            ACTION_RESUME -> 12
            ACTION_STOP -> 13
            else -> 0
        }
    }
}
