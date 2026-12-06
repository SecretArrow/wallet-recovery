package io.github.secretarrow.walletrecovery.engine

import io.github.secretarrow.walletrecovery.RecoveryJni
import org.json.JSONObject

/**
 * [EngineApi] backed by the native library.
 *
 * Every method checks [RecoveryJni.libLoadError] before touching the JNI
 * surface: when the library is missing, callers get a failing [EngineResult]
 * (or a fallback [EngineStatus]) instead of an `UnsatisfiedLinkError` crash.
 */
class JniEngineApi : EngineApi {

    override fun parseWallet(path: String): EngineResult =
        guarded { parseResult(RecoveryJni.parseWallet(path)) }

    override fun create(config: EngineConfig): EngineResult =
        guarded { commandResult(RecoveryJni.engineCreate(config.toJson())) }

    override fun start(): EngineResult =
        guarded { commandResult(RecoveryJni.engineStart()) }

    override fun pause(): EngineResult =
        guarded { commandResult(RecoveryJni.enginePause()) }

    override fun resume(): EngineResult =
        guarded { commandResult(RecoveryJni.engineResume()) }

    override fun stop(): EngineResult =
        guarded { commandResult(RecoveryJni.engineStop()) }

    override fun destroy(): EngineResult =
        guarded { commandResult(RecoveryJni.engineDestroy()) }

    override fun status(): EngineStatus {
        if (RecoveryJni.libLoadError != null) return EngineStatus.fallback(LIB_NOT_LOADED)
        return runCatching { EngineStatus.fromJson(RecoveryJni.engineStatus()) }
            .getOrNull()
            ?: EngineStatus.fallback("invalid engine status")
    }

    private fun guarded(command: () -> EngineResult): EngineResult {
        if (RecoveryJni.libLoadError != null) {
            return EngineResult(ok = false, error = LIB_NOT_LOADED)
        }
        return runCatching(command).getOrElse { t ->
            EngineResult(ok = false, error = t.message ?: t.javaClass.simpleName)
        }
    }

    private fun commandResult(json: String): EngineResult {
        val o = JSONObject(json)
        return if (o.optBoolean("ok", false)) {
            EngineResult(ok = true)
        } else {
            EngineResult(ok = false, error = o.optStringOrNull("error"))
        }
    }

    private fun parseResult(json: String): EngineResult {
        val o = JSONObject(json)
        return if (o.optBoolean("ok", false)) {
            EngineResult(
                ok = true,
                parsedWallet = ParsedWallet(
                    salt = o.optString("salt"),
                    rounds = o.optLong("rounds", 0L),
                    method = o.optInt("method", 0),
                    cryptedKeyHex = o.optString("cryptedKey"),
                    fingerprint = o.optString("fingerprint")
                )
            )
        } else {
            EngineResult(ok = false, error = o.optStringOrNull("error"))
        }
    }

    private fun JSONObject.optStringOrNull(key: String): String? =
        if (isNull(key)) null else optString(key)

    companion object {
        const val LIB_NOT_LOADED = "native library not loaded"
    }
}
