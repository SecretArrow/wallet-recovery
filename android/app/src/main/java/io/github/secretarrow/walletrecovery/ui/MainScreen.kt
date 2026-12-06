package io.github.secretarrow.walletrecovery.ui

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.secretarrow.walletrecovery.R
import io.github.secretarrow.walletrecovery.engine.EngineStatus
import io.github.secretarrow.walletrecovery.util.Formatters
import io.github.secretarrow.walletrecovery.util.PasswordFile
import kotlinx.coroutines.delay
import java.io.File

@Composable
fun MainScreen(viewModel: RecoveryViewModel) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    MainScreenContent(
        uiState = uiState,
        onSelectWallet = viewModel::selectWallet,
        onPresetChange = viewModel::setCharsetPreset,
        onCustomCharsetChange = viewModel::setCustomCharset,
        onWorkersChange = viewModel::setWorkersText,
        onIncrementMinLen = viewModel::incrementMinLen,
        onDecrementMinLen = viewModel::decrementMinLen,
        onIncrementMaxLen = viewModel::incrementMaxLen,
        onDecrementMaxLen = viewModel::decrementMaxLen,
        onStart = viewModel::start,
        onPause = viewModel::pause,
        onResume = viewModel::resume,
        onStop = viewModel::stop
    )
}

@Composable
private fun MainScreenContent(
    uiState: UiState,
    onSelectWallet: (Uri) -> Unit,
    onPresetChange: (CharsetPreset) -> Unit,
    onCustomCharsetChange: (String) -> Unit,
    onWorkersChange: (String) -> Unit,
    onIncrementMinLen: () -> Unit,
    onDecrementMinLen: () -> Unit,
    onIncrementMaxLen: () -> Unit,
    onDecrementMaxLen: () -> Unit,
    onStart: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onStop: () -> Unit
) {
    val context = LocalContext.current
    val walletPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) onSelectWallet(uri)
    }
    val notificationPermission = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) {
        // Result ignored: the recovery runs regardless; notifications are optional.
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .systemBarsPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        HeaderSection()

        WalletSection(
            walletInfo = uiState.walletInfo,
            loading = uiState.walletLoading,
            error = uiState.walletError,
            onSelectWallet = { walletPicker.launch(arrayOf("*/*")) }
        )

        ConfigurationSection(
            preset = uiState.charsetPreset,
            customCharset = uiState.customCharset,
            minLen = uiState.minLen,
            maxLen = uiState.maxLen,
            workersText = uiState.workersText,
            searchSpaceEstimate = uiState.searchSpaceEstimate,
            configError = uiState.configError,
            onPresetChange = onPresetChange,
            onCustomCharsetChange = onCustomCharsetChange,
            onWorkersChange = onWorkersChange,
            onIncrementMinLen = onIncrementMinLen,
            onDecrementMinLen = onDecrementMinLen,
            onIncrementMaxLen = onIncrementMaxLen,
            onDecrementMaxLen = onDecrementMaxLen
        )

        ControlSection(
            canStart = uiState.canStart,
            engineState = uiState.engineStatus?.state,
            onStart = {
                requestNotificationPermissionIfNeeded(context, notificationPermission::launch)
                onStart()
            },
            onPause = onPause,
            onResume = onResume,
            onStop = onStop
        )

        StatusSection(status = uiState.engineStatus)

        val foundPassword = uiState.engineStatus?.foundPassword
        if (foundPassword != null) {
            ResultSection(password = foundPassword)
        }
    }
}

@Composable
private fun HeaderSection() {
    Column {
        Text(
            stringResource(R.string.app_name),
            style = MaterialTheme.typography.headlineMedium
        )
        Text(
            stringResource(R.string.header_subtitle),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant
        )
    }
}

@Composable
private fun WalletSection(
    walletInfo: LoadedWalletInfo?,
    loading: Boolean,
    error: String?,
    onSelectWallet: () -> Unit
) {
    SectionCard(title = stringResource(R.string.section_wallet)) {
        Button(onClick = onSelectWallet, enabled = !loading) {
            Text(
                stringResource(
                    if (loading) R.string.wallet_loading else R.string.select_wallet
                )
            )
        }
        if (walletInfo != null) {
            InfoRow(label = stringResource(R.string.label_salt), value = walletInfo.salt)
            InfoRow(
                label = stringResource(R.string.label_rounds),
                value = walletInfo.rounds.toString()
            )
            InfoRow(
                label = stringResource(R.string.label_crypted_key),
                value = walletInfo.cryptedKeyPreview
            )
            InfoRow(
                label = stringResource(R.string.label_fingerprint),
                value = walletInfo.fingerprint
            )
        }
        if (error != null) {
            Text(
                error,
                color = MaterialTheme.colorScheme.error,
                style = MaterialTheme.typography.bodySmall
            )
        }
    }
}

@Composable
private fun ConfigurationSection(
    preset: CharsetPreset,
    customCharset: String,
    minLen: Int,
    maxLen: Int,
    workersText: String,
    searchSpaceEstimate: String,
    configError: String?,
    onPresetChange: (CharsetPreset) -> Unit,
    onCustomCharsetChange: (String) -> Unit,
    onWorkersChange: (String) -> Unit,
    onIncrementMinLen: () -> Unit,
    onDecrementMinLen: () -> Unit,
    onIncrementMaxLen: () -> Unit,
    onDecrementMaxLen: () -> Unit
) {
    SectionCard(title = stringResource(R.string.section_configuration)) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            CharsetPresetDropdown(selected = preset, onSelect = onPresetChange)

            if (preset == CharsetPreset.CUSTOM) {
                OutlinedTextField(
                    value = customCharset,
                    onValueChange = onCustomCharsetChange,
                    label = { Text(stringResource(R.string.custom_charset_label)) },
                    supportingText = {
                        Text(stringResource(R.string.custom_charset_hint))
                    },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
            }

            StepperRow(
                label = stringResource(R.string.min_length_label),
                value = minLen,
                onDecrement = onDecrementMinLen,
                onIncrement = onIncrementMinLen
            )
            StepperRow(
                label = stringResource(R.string.max_length_label),
                value = maxLen,
                onDecrement = onDecrementMaxLen,
                onIncrement = onIncrementMaxLen
            )

            OutlinedTextField(
                value = workersText,
                onValueChange = onWorkersChange,
                label = { Text(stringResource(R.string.workers_label)) },
                placeholder = { Text(stringResource(R.string.workers_hint)) },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                singleLine = true,
                modifier = Modifier.fillMaxWidth()
            )

            if (searchSpaceEstimate.isNotEmpty()) {
                Text(
                    stringResource(R.string.search_space_format, searchSpaceEstimate),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
            if (configError != null) {
                Text(
                    configError,
                    color = MaterialTheme.colorScheme.error,
                    style = MaterialTheme.typography.bodySmall
                )
            }
        }
    }
}

@Composable
private fun ControlSection(
    canStart: Boolean,
    engineState: String?,
    onStart: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onStop: () -> Unit
) {
    SectionCard(title = stringResource(R.string.section_control)) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = onStart, enabled = canStart, modifier = Modifier.fillMaxWidth()) {
                Text(stringResource(R.string.action_start))
            }
            OutlinedButton(
                onClick = onPause,
                enabled = engineState == EngineStatus.STATE_RUNNING,
                modifier = Modifier.fillMaxWidth()
            ) {
                Text(stringResource(R.string.action_pause))
            }
            OutlinedButton(
                onClick = onResume,
                enabled = engineState == EngineStatus.STATE_PAUSED,
                modifier = Modifier.fillMaxWidth()
            ) {
                Text(stringResource(R.string.action_resume))
            }
            OutlinedButton(
                onClick = onStop,
                enabled = engineState == EngineStatus.STATE_RUNNING ||
                    engineState == EngineStatus.STATE_PAUSED ||
                    engineState == EngineStatus.STATE_FOUND ||
                    engineState == EngineStatus.STATE_EXHAUSTED,
                modifier = Modifier.fillMaxWidth()
            ) {
                Text(stringResource(R.string.action_stop))
            }
        }
    }
}

@Composable
private fun StatusSection(status: EngineStatus?) {
    SectionCard(title = stringResource(R.string.section_status)) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                StateChip(state = status?.state)
            }
            ProgressRow(progress = status?.progress ?: 0.0)
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                StatCell(
                    label = stringResource(R.string.stat_tried),
                    value = Formatters.formatCount(status?.tried ?: 0L),
                    modifier = Modifier.weight(1f)
                )
                StatCell(
                    label = stringResource(R.string.stat_rate),
                    value = Formatters.formatRate(status?.ratePerSec ?: 0.0),
                    modifier = Modifier.weight(1f)
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                StatCell(
                    label = stringResource(R.string.stat_elapsed),
                    value = Formatters.formatElapsed(status?.elapsedMs ?: 0L),
                    modifier = Modifier.weight(1f)
                )
                StatCell(
                    label = stringResource(R.string.stat_eta),
                    value = Formatters.formatEta(status?.etaMs),
                    modifier = Modifier.weight(1f)
                )
            }
            StatCell(
                label = stringResource(R.string.stat_next_index),
                value = status?.nextIndex ?: "0",
                modifier = Modifier.fillMaxWidth(),
                mono = true
            )
            val trying = formatTryingNow(status?.currentCandidates.orEmpty())
            if (trying.isNotEmpty()) {
                StatCell(
                    label = stringResource(R.string.stat_trying_now),
                    value = trying,
                    modifier = Modifier.fillMaxWidth(),
                    mono = true
                )
            }
        }
    }
}

/**
 * Compact rendering of the candidates currently being tried, mirroring the
 * CLI: `"ab3" "cd4!" (+4)` — at most 3 entries, each capped at 20 characters
 * (ellipsis-marked), with a `(+N)` marker for the remaining workers. Empty
 * string when no worker has published a candidate yet.
 */
private fun formatTryingNow(candidates: List<String>): String {
    val active = candidates.filter { it.isNotEmpty() }
    if (active.isEmpty()) return ""
    val shown = active.take(TRYING_SHOWN).joinToString(" ") { candidate ->
        val visible = if (candidate.length > TRYING_CHAR_CAP) {
            candidate.take(TRYING_CHAR_CAP) + "…"
        } else {
            candidate
        }
        "\"$visible\""
    }
    val hidden = active.size - minOf(TRYING_SHOWN, active.size)
    return if (hidden > 0) "$shown (+$hidden)" else shown
}

@Composable
private fun ResultSection(password: String) {
    val context = LocalContext.current
    var copied by remember { mutableStateOf(false) }
    val clipboard = remember {
        context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    }
    val passwordFilePath = remember { PasswordFile.passwordFile(context).absolutePath }
    val shareTargetExists = remember(passwordFilePath) { File(passwordFilePath).exists() }

    LaunchedEffect(copied) {
        if (copied) {
            delay(2_000L)
            copied = false
        }
    }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.medium,
        color = Color(0xFFDCFCE7),
        contentColor = Color(0xFF14532D)
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                stringResource(R.string.result_found_title),
                style = MaterialTheme.typography.titleMedium
            )
            SelectionContainer {
                Text(
                    password,
                    fontFamily = FontFamily.Monospace,
                    style = MaterialTheme.typography.headlineSmall
                )
            }
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Button(onClick = {
                    clipboard.setPrimaryClip(ClipData.newPlainText("password", password))
                    copied = true
                }) {
                    Text(
                        stringResource(
                            if (copied) R.string.copied_label else R.string.action_copy
                        )
                    )
                }
                OutlinedButton(
                    onClick = { sharePasswordFile(context, passwordFilePath) },
                    enabled = shareTargetExists
                ) {
                    Text(stringResource(R.string.share_password_file))
                }
            }
            Text(
                stringResource(R.string.password_file_format, passwordFilePath),
                style = MaterialTheme.typography.bodySmall
            )
        }
    }
}

private fun requestNotificationPermissionIfNeeded(context: Context, launch: (String) -> Unit) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        val granted = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS
        ) == PackageManager.PERMISSION_GRANTED
        if (!granted) launch(Manifest.permission.POST_NOTIFICATIONS)
    }
}

private const val TRYING_SHOWN = 3
private const val TRYING_CHAR_CAP = 20

private fun sharePasswordFile(context: Context, path: String) {
    val file = File(path)
    if (!file.exists()) return
    val uri = FileProvider.getUriForFile(context, context.packageName + ".fileprovider", file)
    val sendIntent = Intent(Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(Intent.EXTRA_STREAM, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(
        Intent.createChooser(sendIntent, context.getString(R.string.share_password_file))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    )
}
