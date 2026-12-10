package app.syncden.ui.gates

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import app.syncden.contract.ContractCopy
import app.syncden.ui.AccountState
import app.syncden.ui.AccountViewModel

/**
 * Shows [content] only while the core holds a signed-in account, and until
 * then the core starting, its failure, or the sign-in. [content] gets the
 * account, with how its sign-out is going, and the sign-out itself.
 */
@Composable
fun AccountGate(
    account: AccountViewModel = viewModel(factory = AccountViewModel.Factory),
    content: @Composable (signedIn: AccountState.SignedIn, onSignOut: () -> Unit) -> Unit,
) {
    val state by account.state.collectAsStateWithLifecycle()
    when (val current = state) {
        AccountState.Checking -> LoadingGate(ContractCopy.gatesStarting)
        is AccountState.Failed ->
            ErrorGate(ContractCopy.gatesServiceTitle, ContractCopy.gatesServiceBody, current.message, account::retry)
        is AccountState.SignedOut -> SignInGate(current.signIn, account)
        is AccountState.SignedIn -> content(current, account::signOut)
    }
}
