package io.github.secretarrow.walletrecovery.engine

import org.json.JSONException
import org.json.JSONObject

/** Entry point into the recovery engine, native or faked for tests. */
interface EngineApi {
    fun parseWallet(path: String): EngineResult

    fun create(config: EngineConfig): EngineResult

    fun start(): EngineResult

    fun pause(): EngineResult

    fun resume(): EngineResult

    fun stop(): EngineResult

    fun destroy(): EngineResult

    fun status(): EngineStatus
}

/**
 * Result of a wallet parse or engine command.
 *
 * For a successful [parseWallet] the optional [parsedWallet] payload carries
 * the wallet metadata the UI needs (salt, rounds, crypted key, fingerprint).
 */
data class EngineResult(
    val ok: Boolean,
    val error: String? = null,
    val parsedWallet: ParsedWallet? = null
)

/** Wallet metadata returned by a successful `parseWallet` call. */
data class ParsedWallet(
    val salt: String,
    val rounds: Long,
    val method: Int,
    val cryptedKeyHex: String,
    val fingerprint: String
)

/**
 * Engine configuration; serialized to JSON exactly as the native contract
 * requires (null fields must be emitted as JSON `null`, never omitted).
 */
data class EngineConfig(
    val walletPath: String = "",
    val mkeyHex: String? = null,
    val charsetPreset: String = "full",
    val customCharset: String? = null,
    val minLen: Int = 1,
    val maxLen: Int = 12,
    val workers: Int = 0,
    val batchSize: Int = 0,
    val stateFile: String = ""
) {
    fun toJson(): String = JSONObject().apply {
        put("walletPath", walletPath)
        put("mkeyHex", mkeyHex ?: JSONObject.NULL)
        put("charsetPreset", charsetPreset)
        put("customCharset", customCharset ?: JSONObject.NULL)
        put("minLen", minLen)
        put("maxLen", maxLen)
        put("workers", workers)
        put("batchSize", batchSize)
        put("stateFile", stateFile)
    }.toString()

    companion object {
        /** Parses a config previously stored via [toJson]; null when malformed. */
        fun fromJson(json: String): EngineConfig? = try {
            val o = JSONObject(json)
            EngineConfig(
                walletPath = o.optString("walletPath"),
                mkeyHex = o.optStringOrNull("mkeyHex"),
                charsetPreset = o.optString("charsetPreset", "full"),
                customCharset = o.optStringOrNull("customCharset"),
                minLen = o.optInt("minLen", 1),
                maxLen = o.optInt("maxLen", 12),
                workers = o.optInt("workers", 0),
                batchSize = o.optInt("batchSize", 0),
                stateFile = o.optString("stateFile")
            )
        } catch (e: JSONException) {
            null
        }

        private fun JSONObject.optStringOrNull(key: String): String? =
            if (isNull(key)) null else optString(key)
    }
}

/**
 * Immutable snapshot of the engine state machine.
 * `nextIndex` is kept as a decimal string because it can exceed Long range.
 */
data class EngineStatus(
    val state: String,
    val tried: Long,
    val ratePerSec: Double,
    val elapsedMs: Long,
    val nextIndex: String,
    val progress: Double,
    val etaMs: Long?,
    val foundPassword: String?,
    val lastError: String?,
    val currentCandidates: List<String>,
    val charsetSize: Int,
    val minLen: Int,
    val maxLen: Int,
    val workers: Int,
    val rounds: Long,
    val salt: String,
    val fingerprint: String,
    val stateFile: String
) {
    companion object {
        const val STATE_IDLE = "idle"
        const val STATE_RUNNING = "running"
        const val STATE_PAUSED = "paused"
        const val STATE_STOPPED = "stopped"
        const val STATE_FOUND = "found"
        const val STATE_EXHAUSTED = "exhausted"

        /**
         * Parses engine status JSON (null-safe for `etaMs`, `foundPassword`
         * and `lastError`).
         *
         * @return null when [json] is not a valid JSON object; callers then
         * fall back to [fallback].
         */
        fun fromJson(json: String): EngineStatus? = try {
            val o = JSONObject(json)
            EngineStatus(
                state = o.optString("state", STATE_IDLE),
                tried = o.optLong("tried", 0L),
                ratePerSec = o.optDouble("ratePerSec", 0.0),
                elapsedMs = o.optLong("elapsedMs", 0L),
                nextIndex = o.optString("nextIndex", "0"),
                progress = o.optDouble("progress", 0.0),
                etaMs = o.optLongOrNull("etaMs"),
                foundPassword = o.optStringOrNull("foundPassword"),
                lastError = o.optStringOrNull("lastError"),
                currentCandidates = o.optCurrentCandidates(),
                charsetSize = o.optInt("charsetSize", 0),
                minLen = o.optInt("minLen", 0),
                maxLen = o.optInt("maxLen", 0),
                workers = o.optInt("workers", 0),
                rounds = o.optLong("rounds", 0L),
                salt = o.optString("salt"),
                fingerprint = o.optString("fingerprint"),
                stateFile = o.optString("stateFile")
            )
        } catch (e: JSONException) {
            null
        }

        /** Neutral status used when the engine cannot be reached or is not loaded. */
        fun fallback(error: String? = null): EngineStatus = EngineStatus(
            state = STATE_IDLE,
            tried = 0L,
            ratePerSec = 0.0,
            elapsedMs = 0L,
            nextIndex = "0",
            progress = 0.0,
            etaMs = null,
            foundPassword = null,
            lastError = error,
            currentCandidates = emptyList(),
            charsetSize = 0,
            minLen = 0,
            maxLen = 0,
            workers = 0,
            rounds = 0L,
            salt = "",
            fingerprint = "",
            stateFile = ""
        )

        private fun JSONObject.optLongOrNull(key: String): Long? =
            if (isNull(key)) null else optLong(key)

        private fun JSONObject.optStringOrNull(key: String): String? =
            if (isNull(key)) null else optString(key)

        /** `currentCandidates` is absent in older payloads; missing means empty. */
        private fun JSONObject.optCurrentCandidates(): List<String> {
            val arr = optJSONArray("currentCandidates") ?: return emptyList()
            return List(arr.length()) { index -> arr.optString(index, "") }
        }
    }
}
