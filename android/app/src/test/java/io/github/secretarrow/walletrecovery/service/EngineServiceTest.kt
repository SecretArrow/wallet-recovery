package io.github.secretarrow.walletrecovery.service

import android.app.Application
import android.content.Context
import android.content.Intent
import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import io.github.secretarrow.walletrecovery.engine.EngineConfig
import io.github.secretarrow.walletrecovery.engine.EngineStatus
import io.github.secretarrow.walletrecovery.engine.FakeEngineApi
import io.github.secretarrow.walletrecovery.engine.JniEngineApi
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class EngineServiceTest {

    private lateinit var app: Application
    private lateinit var fakeEngine: FakeEngineApi

    @Before
    fun setUp() {
        app = ApplicationProvider.getApplicationContext()
        fakeEngine = FakeEngineApi()
        EngineService.engineFactory = { fakeEngine }
        EngineBus.status.value = null
        EngineBus.serviceRunning.value = false

        // Seed the persisted config so ACTION_START can create the engine.
        app.getSharedPreferences(EngineService.PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(
                EngineService.KEY_CONFIG_JSON,
                EngineConfig(
                    walletPath = "/tmp/wallet.dat",
                    charsetPreset = "custom",
                    customCharset = "ab",
                    minLen = 1,
                    maxLen = 4,
                    stateFile = "/tmp/engine-state.json"
                ).toJson()
            )
            .putString(EngineService.KEY_WALLET_PATH, "/tmp/wallet.dat")
            .commit()
    }

    @After
    fun tearDown() {
        EngineService.engineFactory = { JniEngineApi() }
        EngineBus.status.value = null
        EngineBus.serviceRunning.value = false
    }

    @Test
    fun startRunsForegroundPublishesStatusAndHandlesControls() {
        val controller = Robolectric.buildService(EngineService::class.java)
        val service = controller.create().get()
        val shadowService = shadowOf(service)

        service.onStartCommand(intent(EngineService.ACTION_START), 0, 0)

        // startForeground() must have been requested before action handling.
        assertTrue("service should be in the foreground", shadowService.isForeground)
        assertNotNull(
            "foreground notification should be posted",
            shadowService.lastForegroundNotification
        )

        // The poll loop publishes at least one status; be tolerant of threading.
        waitForStatus()
        assertEquals(EngineStatus.STATE_RUNNING, EngineBus.status.value?.state)
        assertTrue(EngineBus.serviceRunning.value)
        assertTrue(fakeEngine.calls.contains("create"))
        assertTrue(fakeEngine.calls.contains("start"))

        service.onStartCommand(intent(EngineService.ACTION_PAUSE), 0, 0)
        assertTrue(fakeEngine.calls.contains("pause"))

        service.onStartCommand(intent(EngineService.ACTION_RESUME), 0, 0)
        assertTrue(fakeEngine.calls.contains("resume"))

        service.onStartCommand(intent(EngineService.ACTION_STOP), 0, 0)
        assertTrue(fakeEngine.calls.contains("stop"))
        assertTrue(fakeEngine.calls.contains("destroy"))
        assertFalse(EngineBus.serviceRunning.value)

        controller.destroy()
    }

    @Test
    fun stopWithoutStartJustStopsCleanly() {
        val controller = Robolectric.buildService(EngineService::class.java)
        val service = controller.create().get()

        service.onStartCommand(intent(EngineService.ACTION_STOP), 0, 0)

        assertTrue(fakeEngine.calls.contains("stop"))
        assertTrue(fakeEngine.calls.contains("destroy"))
        assertFalse(EngineBus.serviceRunning.value)

        controller.destroy()
    }

    private fun intent(action: String): Intent =
        Intent(app, EngineService::class.java).setAction(action)

    /** Polls with a deadline until the service poll thread publishes a status. */
    private fun waitForStatus() {
        val deadline = System.currentTimeMillis() + 10_000L
        while (EngineBus.status.value == null && System.currentTimeMillis() < deadline) {
            shadowOf(Looper.getMainLooper()).idle()
            try {
                Thread.sleep(20L)
            } catch (e: InterruptedException) {
                Thread.currentThread().interrupt()
                break
            }
        }
        assertNotNull("engine status was never published", EngineBus.status.value)
    }
}
