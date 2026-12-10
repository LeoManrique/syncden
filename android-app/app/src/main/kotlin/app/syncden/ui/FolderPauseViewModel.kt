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

/**
 * Each folder's Pause / Resume: [busy] the folders with a request out,
 * [errors] how a folder's last request failed.
 */
data class PauseState(val busy: Set<String> = emptySet(), val errors: Map<String, PauseFailure> = emptyMap())

/** A failed request: whether it was [pausing] the folder, and why it failed. */
data class PauseFailure(val pausing: Boolean, val message: String)

/**
 * The [errors] still worth showing: of folders still configured ([ids])
 * and not yet in the state their failed request asked for ([paused]).
 */
fun failuresStillOpen(errors: Map<String, PauseFailure>, ids: List<String>, paused: Set<String>): Map<String, PauseFailure> =
    errors.filter { (id, failure) -> id in ids && failure.pausing != (id in paused) }

/**
 * Pauses and resumes folders, one request per folder, each failing on its
 * own. Not optimistic: a folder reads paused when its watch status says so.
 * A folder's message is cleared by its next attempt, when the folder reaches
 * the state its failed request was after, and when the configuration no
 * longer lists it.
 */
class FolderPauseViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow(PauseState())
    val state: StateFlow<PauseState> = mutableState.asStateFlow()

    /** Pause or resume each of [ids]; a folder with a request already out is left alone. */
    fun setPaused(ids: List<String>, paused: Boolean) {
        for (id in ids) {
            if (id in mutableState.value.busy) continue
            mutableState.update { it.copy(busy = it.busy + id, errors = it.errors - id) }
            viewModelScope.launch {
                val error = request(id, paused)
                mutableState.update { state ->
                    state.copy(
                        busy = state.busy - id,
                        errors = if (error != null) state.errors + (id to PauseFailure(paused, error)) else state.errors,
                    )
                }
            }
        }
    }

    /**
     * Drop the messages of folders no longer configured ([ids]), and of
     * folders whose pausedness ([paused]) is what their failed request asked
     * for.
     */
    fun follow(ids: List<String>, paused: Set<String>) {
        mutableState.update { it.copy(errors = failuresStillOpen(it.errors, ids, paused)) }
    }

    /** The failure's words, or `null` when the core did it. */
    private suspend fun request(id: String, paused: Boolean): String? {
        val action = if (paused) PhoneCopy.PAUSE_FOLDER else PhoneCopy.RESUME_FOLDER
        val failure = failureOf { if (paused) core.ipc.pauseFolder(id) else core.ipc.resumeFolder(id) }
        return failure?.let { PhoneCopy.couldNot(action, it) }
    }

    companion object {
        val Factory = viewModelFactory {
            initializer { FolderPauseViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
