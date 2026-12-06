package io.github.secretarrow.walletrecovery.util

import java.math.BigInteger
import java.util.Locale

/** Small, locale-stable formatting helpers shared by UI and notifications. */
object Formatters {

    /** 1234567 -> "1,234,567" */
    fun formatCount(count: Long): String = String.format(Locale.US, "%,d", count)

    /** 456 -> "456/s", 45000 -> "45.0k/s", 1234567 -> "1.23M/s" */
    fun formatRate(ratePerSec: Double): String = when {
        ratePerSec.isNaN() || ratePerSec < 1_000.0 ->
            String.format(Locale.US, "%.0f/s", ratePerSec.coerceAtLeast(0.0))
        ratePerSec < 1_000_000.0 ->
            String.format(Locale.US, "%.1fk/s", ratePerSec / 1_000.0)
        ratePerSec < 1_000_000_000.0 ->
            String.format(Locale.US, "%.2fM/s", ratePerSec / 1_000_000.0)
        else ->
            String.format(Locale.US, "%.2fG/s", ratePerSec / 1_000_000_000.0)
    }

    /** 0.0042 -> "0.42%" */
    fun formatPercent(fraction: Double): String =
        String.format(Locale.US, "%.2f%%", fraction.coerceIn(0.0, 1.0) * 100.0)

    /** 8000 -> "0:00:08", 3723000 -> "1:02:03" */
    fun formatElapsed(elapsedMs: Long): String {
        val totalSeconds = elapsedMs.coerceAtLeast(0L) / 1_000L
        val hours = totalSeconds / 3_600L
        val minutes = (totalSeconds % 3_600L) / 60L
        val seconds = totalSeconds % 60L
        return String.format(Locale.US, "%d:%02d:%02d", hours, minutes, seconds)
    }

    /** null -> "—", 42s -> "42s", 7m -> "7m", 5h -> "5h 07m", 3.5d -> "3d 12h", years -> "1.5y" */
    fun formatEta(etaMs: Long?): String {
        if (etaMs == null || etaMs < 0L) return "—"
        val seconds = etaMs / 1_000L
        return when {
            seconds < 1L -> "<1s"
            seconds < 60L -> "${seconds}s"
            seconds < 3_600L -> "${seconds / 60L}m"
            seconds < 86_400L ->
                String.format(Locale.US, "%dh %02dm", seconds / 3_600L, (seconds % 3_600L) / 60L)
            seconds < SECONDS_PER_YEAR ->
                String.format(Locale.US, "%dd %dh", seconds / 86_400L, (seconds % 86_400L) / 3_600L)
            else ->
                String.format(Locale.US, "%.1fy", seconds / SECONDS_PER_YEAR.toDouble())
        }
    }

    /** 14 -> "14" (exact when small), 6.0e23 -> "≈ 6.0e23" */
    fun formatBigApprox(value: BigInteger): String {
        if (value.signum() <= 0) return "0"
        val digits = value.toString()
        if (digits.length <= EXACT_DIGITS) return digits
        val mantissa = digits.substring(0, 1) + "." + digits.substring(1, 2)
        return "≈ $mantissa" + "e" + (digits.length - 1)
    }

    private const val EXACT_DIGITS = 12
    private const val SECONDS_PER_YEAR = 31_536_000L
}
