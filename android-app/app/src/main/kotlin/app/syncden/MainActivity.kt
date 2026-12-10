package app.syncden

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import app.syncden.ui.gates.AccountGate
import app.syncden.ui.gates.AllFilesAccessGate
import app.syncden.ui.shell.SyncdenShell
import app.syncden.ui.theme.SyncdenTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            SyncdenTheme {
                AllFilesAccessGate {
                    AccountGate { signedIn, onSignOut ->
                        SyncdenShell(signedIn, onSignOut)
                    }
                }
            }
        }
    }
}
