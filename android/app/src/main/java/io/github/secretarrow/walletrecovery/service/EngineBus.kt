package io.github.secretarrow.walletrecovery.service

import io.github.secretarrow.walletrecovery.engine.EngineStatus
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * Process-wide bus between [EngineService] (polls the engine on a background
 * thread) and the UI layer. Both sides are decoupled: the service publishes,
 * the ViewModel collects.
 */
object EngineBus {
    val status = MutableStateFlow<EngineStatus?>(null)
    val serviceRunning = MutableStateFlow(false)
}
