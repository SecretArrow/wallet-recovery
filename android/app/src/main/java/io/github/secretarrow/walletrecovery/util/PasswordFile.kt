package io.github.secretarrow.walletrecovery.util

import android.content.Context
import android.os.Environment
import io.github.secretarrow.walletrecovery.engine.EngineStatus
import java.io.File
import java.time.Instant

/**
 * Writes the human-readable `password.txt` result file into the app's
 * external Documents directory (falling back to the internal files dir).
 */
object PasswordFile {

    const val FILE_NAME = "password.txt"

    fun targetDirectory(context: Context): File =
        context.getExternalFilesDir(Environment.DIRECTORY_DOCUMENTS) ?: context.filesDir

    fun passwordFile(context: Context): File = File(targetDirectory(context), FILE_NAME)

    /**
     * Writes the result file.
     *
     * @param directory optional target directory override (unit tests).
     */
    fun writePasswordFile(context: Context, status: EngineStatus, directory: File? = null): File {
        val dir = directory ?: targetDirectory(context)
        val file = File(dir, FILE_NAME)
        dir.mkdirs()
        file.writeText(formatContents(status))
        return file
    }

    private fun formatContents(status: EngineStatus): String = buildString {
        append(status.foundPassword ?: "")
        append("\n\n")
        append("wallet fingerprint: ").append(status.fingerprint).append('\n')
        append("found at: ").append(Instant.now().toString()).append('\n')
        append("tried: ").append(status.tried).append('\n')
        append("elapsed: ").append(status.elapsedMs).append("ms\n")
    }
}
