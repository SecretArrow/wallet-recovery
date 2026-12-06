package io.github.secretarrow.walletrecovery.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Robolectric is required so that the real org.json implementation is used. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class EngineStatusParseTest {

    @Test
    fun parsesContractSampleWithHugeNextIndexAndNulls() {
        val json = """
            {"state":"running","tried":123,"ratePerSec":45000.5,"elapsedMs":8000,
            "nextIndex":"18446744073709551616","progress":0.0001,"etaMs":123456,
            "foundPassword":null,"lastError":null,"currentCandidates":["ab3","cd4!","","ef5"],
            "charsetSize":95,"minLen":1,"maxLen":12,
            "workers":8,"rounds":25000,"salt":"0011223344556677",
            "fingerprint":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "stateFile":"/data/user/0/io.github.secretarrow.walletrecovery/files/engine-state.json"}
        """.trimIndent()

        val status = EngineStatus.fromJson(json)

        assertNotNull(status)
        status!!
        assertEquals("running", status.state)
        assertEquals(123L, status.tried)
        assertEquals(45000.5, status.ratePerSec, 0.0)
        assertEquals(8000L, status.elapsedMs)
        // nextIndex exceeds Long.MAX_VALUE and must stay an exact string.
        assertEquals("18446744073709551616", status.nextIndex)
        assertEquals(0.0001, status.progress, 0.0)
        assertEquals(123456L, status.etaMs)
        assertNull(status.foundPassword)
        assertNull(status.lastError)
        // one entry per worker slot, empty slots preserved as empty strings
        assertEquals(listOf("ab3", "cd4!", "", "ef5"), status.currentCandidates)
        assertEquals(95, status.charsetSize)
        assertEquals(1, status.minLen)
        assertEquals(12, status.maxLen)
        assertEquals(8, status.workers)
        assertEquals(25000L, status.rounds)
        assertEquals("0011223344556677", status.salt)
        assertEquals(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            status.fingerprint
        )
        assertEquals(
            "/data/user/0/io.github.secretarrow.walletrecovery/files/engine-state.json",
            status.stateFile
        )
    }

    @Test
    fun parsesFoundState() {
        val json = """
            {"state":"found","tried":42,"ratePerSec":0.0,"elapsedMs":1000,
            "nextIndex":"7","progress":1.0,"etaMs":null,"foundPassword":"s3cr3t",
            "lastError":null,"currentCandidates":["s3cr3t","s3cr3t"],"charsetSize":5,"minLen":6,"maxLen":6,"workers":2,
            "rounds":25000,"salt":"aabb","fingerprint":"ccdd","stateFile":"/tmp/s.json"}
        """.trimIndent()

        val status = EngineStatus.fromJson(json)

        assertNotNull(status)
        assertEquals("found", status!!.state)
        assertEquals("s3cr3t", status.foundPassword)
        assertEquals(listOf("s3cr3t", "s3cr3t"), status.currentCandidates)
        assertNull(status.etaMs)
        assertNull(status.lastError)
    }

    @Test
    fun parsesNonAsciiPasswordWithoutDoubleEscaping() {
        // jni-rs encodes CESU-8, so the payload carries real UTF-8 characters
        val json = """
            {"state":"found","tried":1,"ratePerSec":0.0,"elapsedMs":10,
            "nextIndex":"1","progress":1.0,"etaMs":null,"foundPassword":"päss€",
            "lastError":null,"currentCandidates":["päss€"],"charsetSize":5,"minLen":4,"maxLen":4,
            "workers":1,"rounds":25000,"salt":"aabb","fingerprint":"ccdd","stateFile":""}
        """.trimIndent()

        val status = EngineStatus.fromJson(json)

        assertNotNull(status)
        assertEquals("päss€", status!!.foundPassword)
        assertEquals(listOf("päss€"), status.currentCandidates)
    }

    @Test
    fun missingCurrentCandidatesFallsBackToEmptyList() {
        // older native payloads without the field must still parse
        val json = """
            {"state":"running","tried":1,"ratePerSec":1.0,"elapsedMs":10,
            "nextIndex":"1","progress":0.0,"etaMs":null,"foundPassword":null,
            "lastError":null,"charsetSize":5,"minLen":1,"maxLen":2,
            "workers":1,"rounds":25000,"salt":"","fingerprint":"","stateFile":""}
        """.trimIndent()

        val status = EngineStatus.fromJson(json)

        assertNotNull(status)
        assertEquals(emptyList<String>(), status!!.currentCandidates)
    }

    @Test
    fun malformedJsonReturnsNull() {
        assertNull(EngineStatus.fromJson(""))
        assertNull(EngineStatus.fromJson("this is not json"))
        assertNull(EngineStatus.fromJson("{\"state\":\"running\""))
    }

    @Test
    fun configJsonRoundTripKeepsNullsExplicit() {
        val config = EngineConfig(
            walletPath = "/data/wallets/wallet.dat",
            mkeyHex = null,
            charsetPreset = "custom",
            customCharset = "ab c",
            minLen = 1,
            maxLen = 12,
            workers = 0,
            batchSize = 0,
            stateFile = "/data/engine-state.json"
        )

        val json = config.toJson()

        // Null fields must be emitted as JSON null, not omitted.
        assertTrue(json.contains("\"mkeyHex\":null"))
        assertTrue(json.contains("\"customCharset\":\"ab c\""))

        val restored = EngineConfig.fromJson(json)
        assertEquals(config, restored)
    }
}
