package io.github.secretarrow.walletrecovery.ui

import android.app.Application
import android.content.Context
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.github.secretarrow.walletrecovery.R
import io.github.secretarrow.walletrecovery.engine.EngineApi
import io.github.secretarrow.walletrecovery.engine.EngineConfig
import io.github.secretarrow.walletrecovery.engine.EngineStatus
import io.github.secretarrow.walletrecovery.engine.JniEngineApi
import io.github.secretarrow.walletrecovery.service.EngineBus
import io.github.secretarrow.walletrecovery.service.EngineService
import io.github.secretarrow.walletrecovery.util.Formatters
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.math.BigInteger

/** Character-set presets understood by the engine. */
enum class CharsetPreset(val jsonValue: String) {
    FULL("full"),
    LOWER("lower"),
    UPPER("upper"),
    DIGITS("digits"),
    ALNUM("alnum"),
    SYMBOLS("symbols"),
    CUSTOM("custom");

    /** Size for fixed presets; [CUSTOM] derives its size from the custom string. */
    val fixedCharsetSize: Int
        get() = when (this) {
            FULL -> 95
            LOWER -> 26
            UPPER -> 26
            DIGITS -> 10
            ALNUM -> 62
            SYMBOLS -> 33
            CUSTOM -> 0
        }
}

/** Wallet metadata shown in the wallet card. */
data class LoadedWalletInfo(
    val path: String,
    val salt: String,
    val rounds: Long,
    val cryptedKeyPreview: String,
    val fingerprint: String
)

/** Everything the single screen renders. */
data class UiState(
    val walletInfo: LoadedWalletInfo? = null,
    val walletLoading: Boolean = false,
    val walletError: String? = null,
    val charsetPreset: CharsetPreset = CharsetPreset.FULL,
    val customCharset: String = "",
    val minLen: Int = 1,
    val maxLen: Int = 8,
    val workersText: String = "",
    val configError: String? = null,
    val searchSpaceEstimate: String = "",
    val canStart: Boolean = false,
    val engineStatus: EngineStatus? = null,
    val serviceRunning: Boolean = false
)

/** Config + wallet state owned by the ViewModel. */
private data class LocalState(
    val walletInfo: LoadedWalletInfo? = null,
    val walletLoading: Boolean = false,
    val walletError: String? = null,
    val charsetPreset: CharsetPreset = CharsetPreset.FULL,
    val customCharset: String = "",
    val minLen: Int = 1,
    val maxLen: Int = 8,
    val workersText: String = "",
    val configError: String? = null
)

private data class WalletOutcome(val info: LoadedWalletInfo?, val error: String?)

/**
 * ViewModel for the single recovery screen. Combines the local configuration
 * with [EngineBus] state; all engine interaction happens either directly
 * through an injected [EngineApi] (wallet parsing) or via [EngineService].
 */
class RecoveryViewModel(
    application: Application,
    private val engineApi: EngineApi = JniEngineApi(),
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO
) : AndroidViewModel(application) {

    private val app: Application get() = getApplication()

    private val localState = MutableStateFlow(LocalState())

    val uiState: StateFlow<UiState> = combine(
        localState,
        EngineBus.status,
        EngineBus.serviceRunning
    ) { local, status, serviceRunning ->
        local.toUiState(status, serviceRunning)
    }.stateIn(
        scope = viewModelScope,
        started = SharingStarted.Eagerly,
        initialValue = LocalState().toUiState(status = null, serviceRunning = false)
    )

    /** Copies the picked document into the app sandbox and parses it. */
    fun selectWallet(uri: Uri) {
        localState.value = localState.value.copy(walletLoading = true, walletError = null)
        viewModelScope.launch {
            val outcome = withContext(ioDispatcher) { copyAndParseWallet(uri) }
            localState.value = if (outcome.info != null) {
                localState.value.copy(
                    walletLoading = false,
                    walletInfo = outcome.info,
                    walletError = null
                )
            } else {
                localState.value.copy(
                    walletLoading = false,
                    walletInfo = null,
                    walletError = outcome.error ?: app.getString(R.string.error_wallet_read)
                )
            }
        }
    }

    fun setCharsetPreset(preset: CharsetPreset) {
        updateLocalState { it.copy(charsetPreset = preset, configError = null) }
    }

    fun setCustomCharset(value: String) {
        updateLocalState { it.copy(customCharset = value, configError = null) }
    }

    fun setWorkersText(value: String) {
        updateLocalState {
            it.copy(workersText = value.filter { c -> c.isDigit() }.take(3), configError = null)
        }
    }

    fun incrementMinLen() = setMinLen(localState.value.minLen + 1)

    fun decrementMinLen() = setMinLen(localState.value.minLen - 1)

    fun incrementMaxLen() = setMaxLen(localState.value.maxLen + 1)

    fun decrementMaxLen() = setMaxLen(localState.value.maxLen - 1)

    fun setMinLen(value: Int) {
        updateLocalState {
            it.copy(minLen = value.coerceIn(MIN_LENGTH_LIMIT, MAX_LENGTH_LIMIT), configError = null)
        }
    }

    fun setMaxLen(value: Int) {
        updateLocalState {
            it.copy(maxLen = value.coerceIn(MIN_LENGTH_LIMIT, MAX_LENGTH_LIMIT), configError = null)
        }
    }

    /** Validates the configuration, persists it and starts the foreground service. */
    fun start() {
        val local = localState.value
        val validationError = when {
            local.walletInfo == null -> app.getString(R.string.error_no_wallet)
            local.minLen > local.maxLen -> app.getString(R.string.error_length_range)
            local.charsetPreset == CharsetPreset.CUSTOM && local.customCharset.isEmpty() ->
                app.getString(R.string.error_custom_charset)
            else -> null
        }
        if (validationError != null) {
            localState.value = local.copy(configError = validationError)
            return
        }
        val walletInfo = local.walletInfo ?: return
        localState.value = local.copy(configError = null)

        val config = EngineConfig(
            walletPath = walletInfo.path,
            mkeyHex = null,
            charsetPreset = local.charsetPreset.jsonValue,
            customCharset = if (local.charsetPreset == CharsetPreset.CUSTOM) local.customCharset else null,
            minLen = local.minLen,
            maxLen = local.maxLen,
            workers = local.workersText.trim().toIntOrNull() ?: 0,
            batchSize = 0,
            stateFile = File(app.filesDir, STATE_FILE_NAME).absolutePath
        )
        // The service reads this persisted config on Start (and on a sticky
        // restart, where it re-creates + starts the engine from checkpoint).
        app.getSharedPreferences(EngineService.PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(EngineService.KEY_CONFIG_JSON, config.toJson())
            .putString(EngineService.KEY_WALLET_PATH, config.walletPath)
            .commit()
        EngineService.start(app)
    }

    fun pause() = EngineService.ctl(app, EngineService.ACTION_PAUSE)

    fun resume() = EngineService.ctl(app, EngineService.ACTION_RESUME)

    fun stop() = EngineService.ctl(app, EngineService.ACTION_STOP)

    private fun copyAndParseWallet(uri: Uri): WalletOutcome {
        val walletDir = File(app.filesDir, WALLET_DIR_NAME)
        return try {
            walletDir.mkdirs()
            val target = File(walletDir, WALLET_FILE_NAME)
            val input = app.contentResolver.openInputStream(uri)
                ?: return WalletOutcome(null, app.getString(R.string.error_wallet_read))
            input.use { stream ->
                target.outputStream().use { output -> stream.copyTo(output) }
            }
            val result = engineApi.parseWallet(target.absolutePath)
            val wallet = result.parsedWallet
            if (result.ok && wallet != null) {
                WalletOutcome(
                    info = LoadedWalletInfo(
                        path = target.absolutePath,
                        salt = wallet.salt,
                        rounds = wallet.rounds,
                        cryptedKeyPreview = wallet.cryptedKeyHex.take(KEY_PREVIEW_CHARS) + "…",
                        fingerprint = wallet.fingerprint
                    ),
                    error = null
                )
            } else {
                target.delete()
                WalletOutcome(null, result.error ?: app.getString(R.string.error_wallet_parse))
            }
        } catch (t: Throwable) {
            WalletOutcome(null, app.getString(R.string.error_wallet_read))
        }
    }

    private fun updateLocalState(transform: (LocalState) -> LocalState) {
        localState.value = transform(localState.value)
    }

    private fun LocalState.toUiState(status: EngineStatus?, serviceRunning: Boolean): UiState {
        val charsetSize = if (charsetPreset == CharsetPreset.CUSTOM) {
            customCharset.toList().distinct().size
        } else {
            charsetPreset.fixedCharsetSize
        }
        val estimate = if (charsetSize <= 0 || minLen > maxLen) {
            ""
        } else {
            Formatters.formatBigApprox(searchSpace(charsetSize, minLen, maxLen))
        }
        val state = status?.state
        val configValid = minLen <= maxLen &&
            (charsetPreset != CharsetPreset.CUSTOM || customCharset.isNotEmpty())
        val canStart = walletInfo != null && configValid && (
            state == null ||
                state == EngineStatus.STATE_IDLE ||
                state == EngineStatus.STATE_STOPPED ||
                state == EngineStatus.STATE_EXHAUSTED
            )
        return UiState(
            walletInfo = walletInfo,
            walletLoading = walletLoading,
            walletError = walletError,
            charsetPreset = charsetPreset,
            customCharset = customCharset,
            minLen = minLen,
            maxLen = maxLen,
            workersText = workersText,
            configError = configError,
            searchSpaceEstimate = estimate,
            canStart = canStart,
            engineStatus = status,
            serviceRunning = serviceRunning
        )
    }

    private fun searchSpace(charsetSize: Int, minLen: Int, maxLen: Int): BigInteger {
        val base = BigInteger.valueOf(charsetSize.toLong())
        var total = BigInteger.ZERO
        for (length in minLen..maxLen) {
            total = total.add(base.pow(length))
        }
        return total
    }

    companion object {
        private const val WALLET_DIR_NAME = "wallets"
        private const val WALLET_FILE_NAME = "wallet.dat"
        private const val STATE_FILE_NAME = "engine-state.json"
        private const val KEY_PREVIEW_CHARS = 4
        private const val MIN_LENGTH_LIMIT = 1
        private const val MAX_LENGTH_LIMIT = 64
    }
}
