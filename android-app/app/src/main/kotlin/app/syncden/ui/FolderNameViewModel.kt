package app.syncden.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.core.CoreHost
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The name dialog: [open] while it shows, [saving] while its request is out, [error] why it last failed. */
data class FolderNameState(val open: Boolean = false, val saving: Boolean = false, val error: String? = null)

/**
 * Renames [folderId] (its description; empty shows the id). Not
 * optimistic: the page shows the new name once `config:changed` lands, and
 * the dialog closes when the core answered; a failure keeps it open, with
 * the draft, and says why.
 */
class FolderNameViewModel(private val core: CoreHost, private val folderId: String) : ViewModel() {
    private val mutableState = MutableStateFlow(FolderNameState())
    val state: StateFlow<FolderNameState> = mutableState.asStateFlow()

    fun open() {
        mutableState.value = FolderNameState(open = true)
    }

    /** Close the dialog; kept open while its request is out, so its answer has somewhere to land. */
    fun dismiss() {
        if (mutableState.value.saving) return
        mutableState.value = FolderNameState()
    }

    fun save(description: String) {
        if (mutableState.value.saving) return
        mutableState.update { it.copy(saving = true, error = null) }
        viewModelScope.launch {
            val failure = failureOf { core.ipc.updateFolder(folderId, description.trim()) }
            mutableState.value =
                if (failure == null) {
                    FolderNameState()
                } else {
                    FolderNameState(open = true, error = PhoneCopy.couldNot(PhoneCopy.SAVE_NAME, failure))
                }
        }
    }

    companion object {
        fun factory(folderId: String) = viewModelFactory {
            initializer { FolderNameViewModel((this[APPLICATION_KEY] as SyncdenApp).core, folderId) }
        }
    }
}
