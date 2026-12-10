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
 * One editor's saves: [busy] while a request is out (the whole editor
 * waits), [error] why the last one failed, and [saved] the last edits the
 * core took, which lets the edits drop when they still hold them.
 */
data class IgnoreEditState(val busy: Boolean = false, val error: String? = null, val saved: Saved? = null)

/**
 * Edits the core took, over the rules the screen showed when they were saved
 * ([before]), and the rules the core holds once it took them ([after]: read
 * back from it, or the saved rules when that read fails); [seq] tells two
 * saves of the same edits apart.
 */
data class Saved(val edits: RulesEdits, val before: FolderRules, val after: FolderRules, val seq: Int)

/**
 * Saves [folderId]'s rules whole (mode, include list and skip list), or
 * every folder's list with `null`, which is skip-only. The core keeps a save
 * at once, online or not, and the editor shows it when `config:changed`
 * lands; a failure says why under the editor until the next attempt.
 */
class IgnorePatternsViewModel(private val core: CoreHost, private val folderId: String?) : ViewModel() {
    private val mutableState = MutableStateFlow(IgnoreEditState())
    val state: StateFlow<IgnoreEditState> = mutableState.asStateFlow()

    private var seq = 0

    /**
     * Make [edits] over [before] the rules; nothing while a request is out.
     * Every line goes, blank ones included, so the core's "line N" names the
     * line on screen.
     */
    fun save(edits: RulesEdits, before: FolderRules) {
        if (mutableState.value.busy) return
        val draft = edits.over(before)
        mutableState.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            val failure = failureOf {
                if (folderId == null) {
                    core.ipc.replaceGlobalIgnore(patternLines(draft.ignore))
                } else {
                    core.ipc.replaceFolderRules(folderId, draft.mode, patternLines(draft.include), patternLines(draft.ignore))
                }
            }
            if (failure != null) {
                mutableState.update { it.copy(busy = false, error = PhoneCopy.couldNot(PhoneCopy.SAVE_PATTERNS, failure)) }
                return@launch
            }
            val after = heldRules() ?: draft.rules
            seq += 1
            mutableState.update { it.copy(busy = false, saved = Saved(edits, before, after, seq)) }
        }
    }

    /** The screen has acted on the save numbered [seq]: a later change of rules is not about it. */
    fun consumeSaved(seq: Int) {
        mutableState.update { if (it.saved?.seq == seq) it.copy(saved = null) else it }
    }

    /**
     * The rules the core holds for this editor's scope, as the lines it kept
     * (trimmed, blank ones dropped), or `null` when it cannot be read.
     */
    private suspend fun heldRules(): FolderRules? {
        var held: FolderRules? = null
        failureOf {
            val config = core.ipc.config()
            held = if (folderId == null) {
                FolderRules(ignore = config.global_ignore)
            } else {
                config.folders.firstOrNull { it.id == folderId }?.rules
            }
        }
        return held
    }

    companion object {
        fun factory(folderId: String?) = viewModelFactory {
            initializer { IgnorePatternsViewModel((this[APPLICATION_KEY] as SyncdenApp).core, folderId) }
        }
    }
}
