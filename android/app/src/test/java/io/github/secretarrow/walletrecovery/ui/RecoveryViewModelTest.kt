package io.github.secretarrow.walletrecovery.ui

import android.app.Application
import android.content.Context
import android.net.Uri
import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import io.github.secretarrow.walletrecovery.engine.EngineConfig
import io.github.secretarrow.walletrecovery.engine.EngineResult
import io.github.secretarrow.walletrecovery.engine.FakeEngineApi
import io.github.secretarrow.walletrecovery.service.EngineService
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.io.ByteArrayInputStream
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RecoveryViewModelTest {

    private lateinit var app: Application
    private lateinit var fakeEngine: FakeEngineApi
    private lateinit var viewModel: RecoveryViewModel

    @Before
    fun setUp() {
        app = ApplicationProvider.getApplicationContext()
        fakeEngine = FakeEngineApi()
        // Unconfined IO dispatcher keeps selectWallet() synchronous in tests.
        viewModel = RecoveryViewModel(app, fakeEngine, Dispatchers.Unconfined)
        shadowOf(app).clearStartedServices()
    }

    @Test
    fun selectWalletParsesAndStoresWalletInfo() {
        val uri = registerWalletStream()

        viewModel.selectWallet(uri)
        idleMainLooper()

        val state = viewModel.uiState.value
        assertNull(state.walletError)
        val info = state.walletInfo
        assertNotNull(info)
        val walletInfo = info!!
        assertEquals(
            File(File(app.filesDir, "wallets"), "wallet.dat").absolutePath,
            walletInfo.path
        )
        assertEquals("0011223344556677", walletInfo.salt)
        assertEquals(25_000L, walletInfo.rounds)
        assertTrue(walletInfo.cryptedKeyPreview.startsWith("a1b2"))
        assertEquals(64, walletInfo.fingerprint.length)
        assertTrue(File(walletInfo.path).exists())
    }

    @Test
    fun selectWalletFailureShowsInlineError() {
        fakeEngine.parseWalletResult = EngineResult(ok = false, error = "not a wallet")
        val uri = registerWalletStream()

        viewModel.selectWallet(uri)
        idleMainLooper()

        assertNull(viewModel.uiState.value.walletInfo)
        assertEquals("not a wallet", viewModel.uiState.value.walletError)
    }

    @Test
    fun invalidLengthRangeShowsErrorAndDoesNotStartService() {
        selectWalletSuccessfully()

        viewModel.setMaxLen(3)
        viewModel.setMinLen(5)
        viewModel.start()
        idleMainLooper()

        assertNotNull(viewModel.uiState.value.configError)
        assertNull(shadowOf(app).peekNextStartedService())
    }

    @Test
    fun emptyCustomCharsetShowsErrorAndDoesNotStartService() {
        selectWalletSuccessfully()

        viewModel.setCharsetPreset(CharsetPreset.CUSTOM)
        viewModel.start()
        idleMainLooper()

        assertNotNull(viewModel.uiState.value.configError)
        assertNull(shadowOf(app).peekNextStartedService())
    }

    @Test
    fun searchSpaceEstimateSumsPowers() {
        viewModel.setCharsetPreset(CharsetPreset.CUSTOM)
        viewModel.setCustomCharset("ab")
        viewModel.setMinLen(1)
        viewModel.setMaxLen(3)
        idleMainLooper()

        // 2^1 + 2^2 + 2^3 = 14, small enough to stay exact.
        assertEquals("14", viewModel.uiState.value.searchSpaceEstimate)
    }

    @Test
    fun startWithValidConfigPersistsAndStartsService() {
        selectWalletSuccessfully()
        viewModel.setCharsetPreset(CharsetPreset.CUSTOM)
        viewModel.setCustomCharset("s3cr3t")
        viewModel.setMinLen(6)
        viewModel.setMaxLen(6)
        viewModel.setWorkersText("2")
        idleMainLooper()

        assertTrue(viewModel.uiState.value.canStart)

        viewModel.start()
        idleMainLooper()

        val started = shadowOf(app).peekNextStartedService()
        assertNotNull(started)
        assertEquals(EngineService.ACTION_START, started!!.action)

        val prefs = app.getSharedPreferences(EngineService.PREFS_NAME, Context.MODE_PRIVATE)
        val configJson = prefs.getString(EngineService.KEY_CONFIG_JSON, null)
        assertNotNull(configJson)
        val config = EngineConfig.fromJson(configJson!!)
        assertEquals("custom", config!!.charsetPreset)
        assertEquals("s3cr3t", config.customCharset)
        assertEquals(6, config.minLen)
        assertEquals(6, config.maxLen)
        assertEquals(2, config.workers)
        assertTrue(config.walletPath.endsWith("wallets/wallet.dat"))
    }

    private fun selectWalletSuccessfully() {
        viewModel.selectWallet(registerWalletStream())
        idleMainLooper()
        assertNotNull(viewModel.uiState.value.walletInfo)
    }

    private fun registerWalletStream(): Uri {
        val uri = Uri.parse("content://test.provider/wallet.dat")
        shadowOf(app.contentResolver).registerInputStream(uri, ByteArrayInputStream(ByteArray(128)))
        return uri
    }

    private fun idleMainLooper() {
        shadowOf(Looper.getMainLooper()).idle()
    }
}
