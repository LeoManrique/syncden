package app.syncden.ui.addfolder

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.AddFolderRequest
import app.syncden.contract.FolderMode
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.storage.AllFilesAccessMissingException
import app.syncden.ui.PhoneCopy
import app.syncden.ui.RulesDraft
import app.syncden.ui.patternLines
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** Which form an add came from: the folder picked at [path], joining [joining]'s id or new with `null`. */
data class AddSource(val joining: String?, val path: String)

/**
 * The add in hand, from [source]'s form: [adding] while it is out, [error]
 * why the folder was not added, and [added] once it was.
 */
data class FolderAdd(
    val source: AddSource,
    val adding: Boolean = false,
    val error: String? = null,
    val added: AddedFolder? = null,
)

/** A folder the core took under [id]. */
data class AddedFolder(val id: String)

/** Why [id] is refused before it is sent: this device already has a folder by it. */
fun addFolderProblem(id: String, localIds: Set<String>): String? =
    if (id in localIds) PhoneCopy.couldNot(PhoneCopy.ADD_FOLDER, PhoneCopy.DUPLICATE_ID) else null

/** What an add does with its rules. */
sealed interface AddRules {
    /**
     * A new folder, or a joined one whose stored rules could not be loaded:
     * [draft] joins whatever the folder holds.
     */
    data class Join(val draft: RulesDraft) : AddRules

    /** A joined folder's stored rules left as shown: nothing to join, so a change made elsewhere meanwhile stands. */
    data object AsStored : AddRules

    /** A joined folder's stored rules the user edited: [draft] replaces them on every device. */
    data class Replace(val draft: RulesDraft) : AddRules
}

/**
 * The add for [rules]: every line of each area, blank ones included, so the
 * core's "line N" names the line on screen. A join sends the include list
 * only with "Sync only"; a replace sends it in either mode.
 */
fun addFolderRequest(id: String, path: String, name: String, rules: AddRules): AddFolderRequest {
    val base = AddFolderRequest(id = id, path = path, description = name.trim())
    return when (rules) {
        is AddRules.Join -> base.copy(
            ignore = patternLines(rules.draft.ignore),
            mode = rules.draft.mode,
            include = if (rules.draft.mode == FolderMode.Only) patternLines(rules.draft.include) else emptyList(),
        )
        AddRules.AsStored -> base.copy(ignore = emptyList(), mode = FolderMode.Except, include = emptyList())
        is AddRules.Replace -> base.copy(
            ignore = patternLines(rules.draft.ignore),
            mode = rules.draft.mode,
            include = patternLines(rules.draft.include),
            replace = true,
        )
    }
}

/**
 * Adds a folder with its staged rules in one request, so its first walk
 * already applies them. Held for the activity, so leaving the form does not
 * cancel an add; one add at a time, and the folder list learns of it from
 * `config:changed`.
 */
class FolderAddViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow<FolderAdd?>(null)
    val state: StateFlow<FolderAdd?> = mutableState.asStateFlow()

    /**
     * Add [source]'s folder as [id] (the joined folder's id when joining)
     * and [name], with [rules]. Nothing while an add is out; refused
     * before it is sent when [localIds] already hold the id.
     */
    fun submit(source: AddSource, id: String, name: String, rules: AddRules, localIds: Set<String>) {
        if (mutableState.value?.adding == true) return
        val folderId = (source.joining ?: id).trim()
        if (folderId.isEmpty()) return
        addFolderProblem(folderId, localIds)?.let { problem ->
            mutableState.value = FolderAdd(source, error = problem)
            return
        }
        mutableState.value = FolderAdd(source, adding = true)
        viewModelScope.launch {
            val request = addFolderRequest(folderId, source.path, name, rules)
            val failure = addFolder(request)
            mutableState.value =
                if (failure != null) {
                    FolderAdd(source, error = PhoneCopy.couldNot(PhoneCopy.ADD_FOLDER, failure))
                } else {
                    FolderAdd(source, added = AddedFolder(folderId))
                }
        }
    }

    /** The shell took the finished add; the next form starts clean. */
    fun handedOff() {
        mutableState.update { if (it?.added != null) null else it }
    }

    /** Signing out drops what the last account's add left, unless one is still out. */
    fun forget() {
        mutableState.update { if (it?.adding == true) it else null }
    }

    /** The core's reason the folder was not added, or `null` when it was. */
    private suspend fun addFolder(request: AddFolderRequest): String? =
        try {
            core.ensureRunning()
            core.ipc.addFolder(request)
            null
        } catch (e: IpcException) {
            e.message ?: PhoneCopy.NO_ANSWER
        } catch (e: CoreException) {
            e.message ?: PhoneCopy.NO_ANSWER
        } catch (e: InternalException) {
            e.message ?: PhoneCopy.NO_ANSWER
        } catch (e: AllFilesAccessMissingException) {
            e.message ?: PhoneCopy.NO_ANSWER
        }

    companion object {
        val Factory = viewModelFactory {
            initializer { FolderAddViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
