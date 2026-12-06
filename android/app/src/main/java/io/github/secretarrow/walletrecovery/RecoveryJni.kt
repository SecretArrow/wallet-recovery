package io.github.secretarrow.walletrecovery

/**
 * JNI bridge to the native recovery engine (`libwr_jni.so`).
 *
 * IMPORTANT: every [external] function will crash the process if the native
 * library failed to load. Always check [libLoadError] first. In practice all
 * calls go through [io.github.secretarrow.walletrecovery.engine.JniEngineApi],
 * which guards against a missing library and returns an inline error instead.
 */
object RecoveryJni {

    /** Populated in [init] when `System.loadLibrary` fails; null when the library loaded fine. */
    @Volatile
    var libLoadError: Throwable? = null
        private set

    init {
        runCatching { System.loadLibrary("wr_jni") }.onFailure { libLoadError = it }
    }

    external fun jniVersion(): String

    external fun parseWallet(path: String): String

    external fun engineCreate(configJson: String): String

    external fun engineStart(): String

    external fun enginePause(): String

    external fun engineResume(): String

    external fun engineStop(): String

    external fun engineStatus(): String

    external fun engineDestroy(): String
}
