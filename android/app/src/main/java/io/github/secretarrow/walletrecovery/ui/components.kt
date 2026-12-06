package io.github.secretarrow.walletrecovery.ui

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Card
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuAnchorType
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import io.github.secretarrow.walletrecovery.R
import io.github.secretarrow.walletrecovery.engine.EngineStatus

/** Titled card used for every section of the single screen. */
@Composable
fun SectionCard(
    title: String,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit
) {
    Card(modifier = modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium)
            content()
        }
    }
}

/** Two-line label/value row used for wallet metadata. */
@Composable
fun InfoRow(label: String, value: String) {
    Column {
        Text(
            label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant
        )
        Text(value, style = MaterialTheme.typography.bodyMedium)
    }
}

/** Color-coded chip reflecting the engine state machine. */
@Composable
fun StateChip(state: String?) {
    val (labelRes, color) = when (state) {
        EngineStatus.STATE_RUNNING -> R.string.state_running to ChipBlue
        EngineStatus.STATE_PAUSED -> R.string.state_paused to ChipAmber
        EngineStatus.STATE_FOUND -> R.string.state_found to ChipGreen
        EngineStatus.STATE_EXHAUSTED -> R.string.state_exhausted to ChipGray
        EngineStatus.STATE_STOPPED -> R.string.state_stopped to ChipRed
        EngineStatus.STATE_IDLE -> R.string.state_idle to ChipGray
        else -> R.string.state_not_started to ChipGray
    }
    Surface(
        color = color.copy(alpha = 0.15f),
        contentColor = color,
        shape = MaterialTheme.shapes.small
    ) {
        Text(
            stringResource(labelRes),
            Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
            style = MaterialTheme.typography.labelLarge
        )
    }
}

/** Label + "-" / value / "+" stepper row. */
@Composable
fun StepperRow(
    label: String,
    value: Int,
    onDecrement: () -> Unit,
    onIncrement: () -> Unit
) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        OutlinedButton(onClick = onDecrement, enabled = value > 1) {
            Text(stringResource(R.string.decrement))
        }
        Text(
            value.toString(),
            Modifier.padding(horizontal = 12.dp),
            style = MaterialTheme.typography.titleMedium
        )
        OutlinedButton(onClick = onIncrement, enabled = value < 64) {
            Text(stringResource(R.string.increment))
        }
    }
}

/** One cell of the statistics grid. */
@Composable
fun StatCell(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    mono: Boolean = false
) {
    Column(modifier) {
        Text(
            label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant
        )
        Text(
            value,
            style = MaterialTheme.typography.bodyLarge,
            fontFamily = if (mono) FontFamily.Monospace else null
        )
    }
}

/** Animated progress bar driven by the engine's progress fraction. */
@Composable
fun ProgressRow(progress: Double) {
    val animated by animateFloatAsState(
        targetValue = progress.toFloat().coerceIn(0f, 1f),
        animationSpec = tween(durationMillis = 300),
        label = "progress"
    )
    LinearProgressIndicator(
        progress = { animated },
        modifier = Modifier.fillMaxWidth()
    )
}

/** Read-only dropdown selecting a [CharsetPreset]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CharsetPresetDropdown(
    selected: CharsetPreset,
    onSelect: (CharsetPreset) -> Unit,
    modifier: Modifier = Modifier
) {
    var expanded by remember { mutableStateOf(false) }
    ExposedDropdownMenuBox(
        expanded = expanded,
        onExpandedChange = { expanded = it },
        modifier = modifier
    ) {
        OutlinedTextField(
            value = presetLabel(selected),
            onValueChange = {},
            readOnly = true,
            label = { Text(stringResource(R.string.charset_preset_label)) },
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = expanded) },
            modifier = Modifier
                .fillMaxWidth()
                .menuAnchor(MenuAnchorType.PrimaryNotEditable)
        )
        ExposedDropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false }
        ) {
            CharsetPreset.entries.forEach { preset ->
                DropdownMenuItem(
                    text = { Text(presetLabel(preset)) },
                    onClick = {
                        onSelect(preset)
                        expanded = false
                    }
                )
            }
        }
    }
}

@Composable
private fun presetLabel(preset: CharsetPreset): String = stringResource(
    when (preset) {
        CharsetPreset.FULL -> R.string.preset_full
        CharsetPreset.LOWER -> R.string.preset_lower
        CharsetPreset.UPPER -> R.string.preset_upper
        CharsetPreset.DIGITS -> R.string.preset_digits
        CharsetPreset.ALNUM -> R.string.preset_alnum
        CharsetPreset.SYMBOLS -> R.string.preset_symbols
        CharsetPreset.CUSTOM -> R.string.preset_custom
    }
)

private val ChipBlue = Color(0xFF1D4ED8)
private val ChipAmber = Color(0xFFB45309)
private val ChipGreen = Color(0xFF15803D)
private val ChipRed = Color(0xFFB91C1C)
private val ChipGray = Color(0xFF475569)
