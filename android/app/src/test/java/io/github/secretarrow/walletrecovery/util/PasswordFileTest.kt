package io.github.secretarrow.walletrecovery.util

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import io.github.secretarrow.walletrecovery.engine.testStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PasswordFileTest {

    private lateinit var context: Context

    @Before
    fun setUp() {
        context = ApplicationProvider.getApplicationContext()
    }

    @Test
    fun writesPasswordFirstLineAndMetadata() {
        val status = testStatus(
            state = "found",
            foundPassword = "s3cr3t",
            tried = 123_456L,
            elapsedMs = 8_000L,
            fingerprint = "aabbccdd"
        )
        val directory = File(context.cacheDir, "password-out")

        val file = PasswordFile.writePasswordFile(context, status, directory = directory)

        assertTrue(file.exists())
        assertEquals(File(directory, PasswordFile.FILE_NAME), file)
        val content = file.readText()
        assertEquals("s3cr3t", content.lineSequence().first())
        assertTrue(content.contains("wallet fingerprint: aabbccdd"))
        assertTrue(content.contains("found at:"))
        assertTrue(content.contains("tried: 123456"))
        assertTrue(content.contains("elapsed: 8000ms"))
    }
}
