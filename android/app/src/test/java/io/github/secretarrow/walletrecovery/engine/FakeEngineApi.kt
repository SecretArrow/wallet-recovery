package io.github.secretarrow.walletrecovery.engine

import java.util.concurrent.ConcurrentLinkedDeque
import java.util.concurrent.CopyOnWriteArrayList

/**
 * Scriptable [EngineApi] for unit tests: records every call, returns canned
 * results and can replay a queue of statuses before falling back to
 * [currentStatus]. Safe to use from the service poll thread.
 */
class FakeEngineApi : EngineApi {

    val calls = CopyOnWriteArrayList<String>()

    @Volatile var lastConfig: EngineConfig? = null

    @Volatile var parseWalletResult: EngineResult =
        EngineResult(ok = true, parsedWallet = sampleParsedWallet())

    @Volatile var createResult: EngineResult = EngineResult(ok = true)
    @Volatile var startResult: EngineResult = EngineResult(ok = true)
    @Volatile var pauseResult: EngineResult = EngineResult(ok = true)
    @Volatile var resumeResult: EngineResult = EngineResult(ok = true)
    @Volatile var stopResult: EngineResult = EngineResult(ok = true)
    @Volatile var destroyResult: EngineResult = EngineResult(ok = true)

    @Volatile var currentStatus: EngineStatus =
        testStatus(state = EngineStatus.STATE_RUNNING, tried = 10L)

    private val statusQueue = ConcurrentLinkedDeque<EngineStatus>()

    fun enqueueStatuses(vararg statuses: EngineStatus) {
        statuses.forEach { statusQueue.add(it) }
    }

    fun clearCalls() {
        calls.clear()
    }

    override fun parseWallet(path: String): EngineResult {
        calls.add("parseWallet")
        return parseWalletResult
    }

    override fun create(config: EngineConfig): EngineResult {
        calls.add("create")
        lastConfig = config
        return createResult
    }

    override fun start(): EngineResult {
        calls.add("start")
        return startResult
    }

    override fun pause(): EngineResult {
        calls.add("pause")
        return pauseResult
    }

    override fun resume(): EngineResult {
        calls.add("resume")
        return resumeResult
    }

    override fun stop(): EngineResult {
        calls.add("stop")
        return stopResult
    }

    override fun destroy(): EngineResult {
        calls.add("destroy")
        return destroyResult
    }

    override fun status(): EngineStatus {
        calls.add("status")
        return statusQueue.pollFirst() ?: currentStatus
    }
}

/** Convenience builder used across the tests. */
fun testStatus(
    state: String = EngineStatus.STATE_RUNNING,
    tried: Long = 0L,
    ratePerSec: Double = 0.0,
    elapsedMs: Long = 0L,
    nextIndex: String = "0",
    progress: Double = 0.0,
    etaMs: Long? = null,
    foundPassword: String? = null,
    lastError: String? = null,
    currentCandidates: List<String> = emptyList(),
    charsetSize: Int = 0,
    minLen: Int = 1,
    maxLen: Int = 1,
    workers: Int = 1,
    rounds: Long = 25_000L,
    salt: String = "",
    fingerprint: String = "",
    stateFile: String = ""
): EngineStatus = EngineStatus(
    state = state,
    tried = tried,
    ratePerSec = ratePerSec,
    elapsedMs = elapsedMs,
    nextIndex = nextIndex,
    progress = progress,
    etaMs = etaMs,
    foundPassword = foundPassword,
    lastError = lastError,
    currentCandidates = currentCandidates,
    charsetSize = charsetSize,
    minLen = minLen,
    maxLen = maxLen,
    workers = workers,
    rounds = rounds,
    salt = salt,
    fingerprint = fingerprint,
    stateFile = stateFile
)

/** Realistic successful parseWallet payload. */
fun sampleParsedWallet(): ParsedWallet = ParsedWallet(
    salt = "0011223344556677",
    rounds = 25_000L,
    method = 0,
    cryptedKeyHex = "a1b2c3d4e5f6".repeat(8), // 96 hex chars
    fingerprint = "ff".repeat(32) // 64 hex chars
)
