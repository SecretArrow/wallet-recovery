package io.github.secretarrow.walletrecovery

import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.github.secretarrow.walletrecovery.engine.EngineConfig
import io.github.secretarrow.walletrecovery.engine.JniEngineApi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * End-to-end engine test — runs on an emulator/device with the real
 * `libwr_jni.so` present (see the repo's `e2e-android` workflow).
 *
 * BEFORE RUNNING, patch the two constants below:
 *  - [EXPECTED_PASSWORD] is the passphrase of the generated test wallet.
 *  - [MKEY_HEX] is that wallet's master-key blob (`cryptedKey`, 96 hex
 *    characters) as produced by parseWallet.
 */

// TODO(repo-owner): replace with the real expected passphrase of the test wallet.
const val EXPECTED_PASSWORD = "s3cr3t"

// TODO(repo-owner): replace with the real mkey hex (cryptedKey) of the test wallet.
const val MKEY_HEX =
    "8dda1aa661c10d3f16d579dff2dd96b3c603ce9860353fa97e86e3465cbc4fb85182c2a679ea36fd34bd113739f426ef13364226edce290900000000f4010000"

@RunWith(AndroidJUnit4::class)
class EngineJniInstrumentedTest {

    @Test
    fun jniVersionIsReported() {
        assumeTrue(RecoveryJni.libLoadError == null)
        assertTrue(RecoveryJni.jniVersion().isNotBlank())
    }

    @Test
    fun engineFindsKnownPassword() {
        assumeTrue("libwr_jni.so not loaded", RecoveryJni.libLoadError == null)
        val api = JniEngineApi()

        val targetContext = InstrumentationRegistry.getInstrumentation().targetContext
        val stateFile = File(targetContext.filesDir, "test-state.json")
        stateFile.delete()

        val config = EngineConfig(
            mkeyHex = MKEY_HEX,
            charsetPreset = "custom",
            customCharset = "s3crt",
            minLen = 6,
            maxLen = 6,
            workers = 2,
            batchSize = 0,
            stateFile = stateFile.absolutePath
        )

        val createResult = api.create(config)
        assertTrue("engineCreate failed: ${createResult.error}", createResult.ok)
        val startResult = api.start()
        assertTrue("engineStart failed: ${startResult.error}", startResult.ok)

        val deadline = SystemClock.elapsedRealtime() + 120_000L
        var status = api.status()
        while (
            status.state != "found" &&
            status.state != "exhausted" &&
            SystemClock.elapsedRealtime() < deadline
        ) {
            SystemClock.sleep(500L)
            status = api.status()
        }

        assertEquals("found", status.state)
        assertEquals(EXPECTED_PASSWORD, status.foundPassword)
        assertTrue(api.destroy().ok)
    }
}
