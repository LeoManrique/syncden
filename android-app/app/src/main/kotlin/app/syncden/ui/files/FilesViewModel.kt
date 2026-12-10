package app.syncden.ui.files

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.ContractCopy
import app.syncden.contract.EventKind
import app.syncden.contract.RemoteFileStateInfo
import app.syncden.contract.TrackedFile
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.core.StreamEvent
import app.syncden.ui.PhoneCopy
import app.syncden.ui.QueueViewModel
import app.syncden.ui.basename
import app.syncden.ui.fillCopy
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.consumeEach
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Every folder's files as the Files tab shows them: [index] over the local
 * index's rows and [remote], what this device has confirmed on the relay.
 * [deleting] holds the files with a delete out, [deleteErrors] one message per
 * file, and [expanded] the open tree keys (kept here, not in saved state).
 */
data class FilesState(
    val index: FileIndex = FileIndex.Empty,
    val remote: Map<FileRef, RemoteFileStateInfo> = emptyMap(),
    val loaded: Boolean = false,
    val failed: Boolean = false,
    val deleting: Set<FileRef> = emptySet(),
    val deleteErrors: Map<FileRef, String> = emptyMap(),
    val expanded: Set<String> = emptySet(),
)

/**
 * The Files tab's rows: both lists read for every folder while the tab shows
 * ([watch]), and again on each push that moves a row and on a resync. Reads go
 * through one worker, so a burst of pushes folds into one trailing read.
 */
class FilesViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow(FilesState())
    val state: StateFlow<FilesState> = mutableState.asStateFlow()

    private var watching = false

    // The folders whose group was opened: each opens once, closing it after that holds.
    private val opened = mutableSetOf<String>()

    private val wake = Channel<Unit>(Channel.CONFLATED)

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events.collect { event ->
                if (event is StreamEvent.Resync || event is StreamEvent.Core && event.kind in ROW_EVENTS) reload()
            }
        }
        viewModelScope.launch {
            wake.consumeEach { read() }
        }
    }

    /** The tab shows: read now, and on every push from now on. */
    fun watch() {
        watching = true
        wake.trySend(Unit)
    }

    /** The tab no longer shows. */
    fun unwatch() {
        watching = false
    }

    /** Read again after the first read failed. */
    fun retry() {
        mutableState.update { it.copy(failed = false) }
        wake.trySend(Unit)
    }

    /** Opens the group of each of [folderIds] not opened before: every group starts open, a folder added later included. */
    fun openGroups(folderIds: List<String>) {
        val fresh = folderIds.filter(opened::add)
        if (fresh.isEmpty()) return
        mutableState.update { state -> state.copy(expanded = state.expanded + fresh.map { treeKey(it, path = "") }) }
    }

    /** Opens or closes the group or directory under [key]. */
    fun toggle(key: String) {
        mutableState.update { it.copy(expanded = if (key in it.expanded) it.expanded - key else it.expanded + key) }
    }

    /** Expand All ([keys], every folder's) or Collapse All (none). */
    fun setExpanded(keys: Set<String>) {
        mutableState.update { it.copy(expanded = keys) }
    }

    /** Opens the group and the directories that hold [ref], so its row shows. */
    fun reveal(ref: FileRef) {
        mutableState.update { it.copy(expanded = it.expanded + treeKey(ref.folderId, path = "") + ref.directoryKeys) }
    }

    /**
     * The confirmed delete on every device: one attempt for [ref], and
     * [onAccepted] once the core took it. A refusal only sets the file's
     * message; the file itself leaves through the core's pushes.
     */
    fun delete(ref: FileRef, onAccepted: () -> Unit) {
        val current = mutableState.value
        val remote = current.remote[ref] ?: return
        if (ref in current.deleting) return
        mutableState.update { it.copy(deleting = it.deleting + ref, deleteErrors = it.deleteErrors - ref) }
        viewModelScope.launch {
            val detail =
                try {
                    core.ipc.deleteRemoteFile(ref.folderId, remote.file_identity_id)
                    null
                } catch (e: IpcException) {
                    // The core may have taken it after the deadline: a read shows its `pending_delete`.
                    if (e.status == null) reload()
                    notDeleted(ref, e)
                } catch (e: CoreException) {
                    notDeleted(ref, e)
                } catch (e: InternalException) {
                    notDeleted(ref, e)
                }
            val message = detail?.let { fillCopy(ContractCopy.filesDeleteFailed, "name" to basename(ref.path), "detail" to it) }
            mutableState.update { state ->
                // A file that left the relay-side list meanwhile takes no message.
                val errors = if (message != null && ref in state.remote) state.deleteErrors + (ref to message) else state.deleteErrors
                state.copy(deleting = state.deleting - ref, deleteErrors = errors)
            }
            if (detail == null) onAccepted()
        }
    }

    /** The user cancelled the confirm a message sits under. */
    fun dismissDeleteError(ref: FileRef) {
        mutableState.update { it.copy(deleteErrors = it.deleteErrors - ref) }
    }

    private fun reload() {
        if (watching) wake.trySend(Unit)
    }

    private suspend fun read() {
        val (index, remote) =
            try {
                withContext(Dispatchers.Default) { fetch() }
            } catch (e: IpcException) {
                return unread(e)
            } catch (e: CoreException) {
                return unread(e)
            } catch (e: InternalException) {
                return unread(e)
            }
        mutableState.update {
            it.copy(
                index = index,
                remote = remote,
                loaded = true,
                failed = false,
                deleteErrors = it.deleteErrors.filterKeys(remote::containsKey),
            )
        }
    }

    /**
     * Both lists for every folder, read together: the rows indexed (the
     * index on screen when they are its own) and the relay-side records by
     * folder and path, the first of a path winning.
     */
    private suspend fun fetch(): Pair<FileIndex, Map<FileRef, RemoteFileStateInfo>> =
        coroutineScope {
            val rows = async { core.ipc.files(folder = null) }
            val states = async { core.ipc.remoteFiles(folder = null) }
            val index = indexOf(rows.await())
            val remote = buildMap { for (state in states.await()) putIfAbsent(FileRef(state.sync_folder, state.remote_path), state) }
            index to remote
        }

    private fun indexOf(rows: List<TrackedFile>): FileIndex {
        val shown = mutableState.value.index
        return if (rows == shown.rows) shown else FileIndex(rows)
    }

    private fun unread(e: Exception) {
        Log.w(TAG, "files read failed: ${e.message}")
        mutableState.update { it.copy(failed = !it.loaded) }
    }

    private fun notDeleted(ref: FileRef, e: Exception): String {
        Log.w(TAG, "delete of ${ref.folderId}/${ref.path} failed: ${e.message}")
        return e.message ?: PhoneCopy.NO_ANSWER
    }

    companion object {
        private const val TAG = "SyncdenFiles"

        /** The pushes after which a row may read differently: a change, a queue move, an ignore edit. */
        private val ROW_EVENTS =
            setOf(EventKind.FileEvent, EventKind.ConfigChanged) + QueueViewModel.UPLOAD_EVENTS + QueueViewModel.DOWNLOAD_EVENTS

        val Factory = viewModelFactory {
            initializer { FilesViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
