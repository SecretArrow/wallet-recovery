package io.github.secretarrow.walletrecovery

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import io.github.secretarrow.walletrecovery.engine.JniEngineApi
import io.github.secretarrow.walletrecovery.ui.MainScreen
import io.github.secretarrow.walletrecovery.ui.RecoveryViewModel
import io.github.secretarrow.walletrecovery.ui.theme.WalletRecoveryTheme

class MainActivity : ComponentActivity() {

    private val viewModel: RecoveryViewModel by lazy {
        ViewModelProvider(
            this,
            viewModelFactory {
                initializer {
                    RecoveryViewModel(
                        application = this[ViewModelProvider.AndroidViewModelFactory.APPLICATION_KEY]!!,
                        engineApi = JniEngineApi()
                    )
                }
            }
        ).get(RecoveryViewModel::class.java)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            WalletRecoveryTheme {
                MainScreen(viewModel = viewModel)
            }
        }
    }
}
