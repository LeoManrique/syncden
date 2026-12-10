package app.syncden.ui.addfolder

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.EventKind
import app.syncden.contract.FolderRulesResponse
import app.syncden.core.CoreHost
import app.syncden.core.StreamEvent
import app.syncden.ui.FolderRules
import app.syncden.ui.failureOf
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** A joined folder's stored rules as the add form knows them. */
sealed interface StoredRules {
    /** The first read is out. */
    data object Loading : StoredRules

    /** The rules the folder holds. */
    data class Known(val rules: FolderRules) : StoredRules

    /** The core never learned them: offline, or the relay did not answer. */
    data object Unknown : StoredRules
}

/**
 * The stored rules of [folderId], a folder another device syncs, for the add
 * form: read once the core runs, and again on every `config:changed`. A failed
 * read keeps rules already known. Reads run one at a time, in event order, and
 * events that come while one runs fold into one more read.
 */
class JoinedRulesViewModel(private val core: CoreHost, private val folderId: String) : ViewModel() {
    private val mutableState = MutableStateFlow<StoredRules>(StoredRules.Loading)
    val state: StateFlow<StoredRules> = mutableState.asStateFlow()

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events
                .onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
                .filter { event -> event is StreamEvent.Resync || (event is StreamEvent.Core && event.kind == EventKind.ConfigChanged) }
                .conflate()
                .collect { read() }
        }
    }

    private suspend fun read() {
        var answer: FolderRulesResponse? = null
        failureOf { answer = core.ipc.folderRules(folderId) }
        val known = answer?.takeIf { it.known }
        mutableState.update { current ->
            when {
                known != null -> StoredRules.Known(FolderRules(known.mode, known.include, known.ignore))
                current is StoredRules.Known -> current
                else -> StoredRules.Unknown
            }
        }
    }

    companion object {
        fun factory(folderId: String) = viewModelFactory {
            initializer { JoinedRulesViewModel((this[APPLICATION_KEY] as SyncdenApp).core, folderId) }
        }
    }
}
