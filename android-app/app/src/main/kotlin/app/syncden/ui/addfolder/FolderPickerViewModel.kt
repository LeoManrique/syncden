package app.syncden.ui.addfolder

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.storage.SharedStorage
import app.syncden.ui.PhoneCopy
import java.io.File
import java.io.IOException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * Where the picker is: [dir] and the folders it offers ([folders] `null`
 * while listing or when it cannot be listed, told apart by [loading]). The
 * create dialog is open while [newFolderOpen]; [newFolderProblem] is why
 * the last name could not be created.
 */
data class FolderPickerState(
    val dir: File,
    val isRoot: Boolean,
    val folders: List<File>? = null,
    val loading: Boolean = true,
    val newFolderOpen: Boolean = false,
    val newFolderProblem: String? = null,
)

/**
 * The folder picker: walks the phone's shared storage from its root and
 * creates folders in it. The folder it shows is the one the form adds.
 */
class FolderPickerViewModel(private val storage: SharedStorage) : ViewModel() {
    private val mutableState = MutableStateFlow(FolderPickerState(storage.root, isRoot = true))
    val state: StateFlow<FolderPickerState> = mutableState.asStateFlow()

    init {
        open(storage.root)
    }

    /** Show [dir]. */
    fun open(dir: File) {
        mutableState.update { it.copy(dir = dir, isRoot = storage.isRoot(dir), folders = null, loading = true) }
        viewModelScope.launch {
            val folders = storage.subfolders(dir)
            // A newer open may have moved on while this one listed.
            mutableState.update { if (it.dir == dir) it.copy(folders = folders, loading = false) else it }
        }
    }

    /** Go up one level; nothing at the root, where there is nowhere up to go. */
    fun up() {
        val current = mutableState.value
        if (!current.isRoot) open(current.dir.parentFile ?: storage.root)
    }

    fun showNewFolder() {
        mutableState.update { it.copy(newFolderOpen = true, newFolderProblem = null) }
    }

    fun dismissNewFolder() {
        mutableState.update { it.copy(newFolderOpen = false, newFolderProblem = null) }
    }

    /** The name was edited: the last attempt's failure no longer describes it. */
    fun newFolderNameChanged() {
        mutableState.update { it.copy(newFolderProblem = null) }
    }

    /** Why [name] cannot be a new folder in [state]'s folder, or `null` when it can. */
    fun newFolderProblem(state: FolderPickerState, name: String): String? =
        storage.newFolderProblem(state.dir, name, state.folders.orEmpty())

    /** Create [name] here and step into it, where "Use this folder" picks it. */
    fun createFolder(name: String) {
        val current = mutableState.value
        val parent = current.dir
        newFolderProblem(current, name)?.let { problem ->
            mutableState.update { it.copy(newFolderProblem = problem) }
            return
        }
        viewModelScope.launch {
            try {
                val created = storage.createFolder(parent, name)
                mutableState.update { it.copy(newFolderOpen = false, newFolderProblem = null) }
                open(created)
            } catch (e: IOException) {
                mutableState.update { it.copy(newFolderProblem = e.message ?: PhoneCopy.CREATE_FAILED) }
            }
        }
    }

    companion object {
        fun factory(storage: SharedStorage) = viewModelFactory {
            initializer { FolderPickerViewModel(storage) }
        }
    }
}
