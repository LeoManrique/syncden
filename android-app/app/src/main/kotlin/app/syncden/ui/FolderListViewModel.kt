package app.syncden.ui

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.ConfigDamage
import app.syncden.contract.ConfigResponse
import app.syncden.contract.EventKind
import app.syncden.contract.FolderInfo
import app.syncden.contract.FolderWatchStatus
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.core.StreamEvent
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * This device's folders as the list shows them. [loaded] is false until the
 * first read, and [error] is why that read failed; a later failed re-read
 * keeps the last list. [damage] set means the configuration was kept unread,
 * so an empty [folders] is not "no folders". [globalIgnore] is the patterns
 * every folder ignores.
 */
data class FolderListState(
    val loaded: Boolean = false,
    val folders: List<FolderInfo> = emptyList(),
    val damage: ConfigDamage? = null,
    val statuses: Map<String, FolderWatchStatus> = emptyMap(),
    val globalIgnore: List<String> = emptyList(),
    val error: String? = null,
)

/**
 * The remove dialog, open for [folder]: [removing] while the request is out,
 * [error] why the last attempt failed.
 */
data class FolderRemoval(
    val folder: FolderInfo,
    val removing: Boolean = false,
    val error: String? = null,
)

/**
 * The folder list and each folder's watch status: read on every resync,
 * replaced by `config:changed`, one status merged per
 * `folder:watch-status-changed`. Every read runs in one collector, in event
 * order, so an older reply never lands over a newer event.
 */
class FolderListViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow(FolderListState())
    val state: StateFlow<FolderListState> = mutableState.asStateFlow()

    private val mutableRemoval = MutableStateFlow<FolderRemoval?>(null)
    val removal: StateFlow<FolderRemoval?> = mutableRemoval.asStateFlow()

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events
                .onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
                .collect { event ->
                    when {
                        event is StreamEvent.Resync -> refresh()
                        event is StreamEvent.Core && event.kind == EventKind.ConfigChanged ->
                            onConfigChanged(event)
                        event is StreamEvent.Core && event.kind == EventKind.FolderWatchStatusChanged ->
                            onStatusChanged(event)
                    }
                }
        }
    }

    /** Open the remove dialog for [folder], unless a removal is already out. */
    fun askRemove(folder: FolderInfo) {
        if (mutableRemoval.value?.removing == true) return
        mutableRemoval.value = FolderRemoval(folder)
    }

    /** Close the remove dialog; kept open while its request is out, so its answer has somewhere to land. */
    fun cancelRemove() {
        if (mutableRemoval.value?.removing == true) return
        mutableRemoval.value = null
    }

    /** Remove the dialog's folder; the dialog closes on success and shows why on failure. */
    fun confirmRemove() {
        val current = mutableRemoval.value ?: return
        if (current.removing) return
        mutableRemoval.value = current.copy(removing = true, error = null)
        viewModelScope.launch {
            val failure = failureOf { core.ipc.removeFolder(current.folder.id) }
            mutableRemoval.value = failure?.let { current.copy(removing = false, error = PhoneCopy.couldNot(PhoneCopy.REMOVE_FOLDER, it)) }
        }
    }

    private suspend fun refresh() {
        try {
            applyConfig(core.ipc.config())
        } catch (e: IpcException) {
            configUnread(e.message)
        } catch (e: CoreException) {
            configUnread(e.message)
        } catch (e: InternalException) {
            configUnread(e.message)
        }
        refreshStatuses()
    }

    /** A failed status read keeps the badges shown: they are refreshed by the next event. */
    private suspend fun refreshStatuses() {
        val statuses =
            try {
                core.ipc.folderStatuses()
            } catch (e: IpcException) {
                return statusesUnread(e)
            } catch (e: CoreException) {
                return statusesUnread(e)
            } catch (e: InternalException) {
                return statusesUnread(e)
            }
        mutableState.update { state -> state.copy(statuses = statuses.statuses.associateBy { it.folder_id }) }
    }

    private suspend fun onConfigChanged(event: StreamEvent.Core) {
        val config = event.payloadAs(ConfigResponse.serializer())
        if (config == null) {
            refresh()
            return
        }
        applyConfig(config)
        refreshStatuses()
    }

    private suspend fun onStatusChanged(event: StreamEvent.Core) {
        val status = event.payloadAs(FolderWatchStatus.serializer())
        if (status == null) {
            refreshStatuses()
            return
        }
        mutableState.update { state -> state.copy(statuses = state.statuses + (status.folder_id to status)) }
    }

    private fun applyConfig(config: ConfigResponse) {
        mutableState.update { state ->
            state.copy(
                loaded = true,
                folders = config.folders,
                damage = config.damage,
                globalIgnore = config.global_ignore,
                error = null,
            )
        }
        // A folder removed from elsewhere takes its idle dialog with it; one
        // being removed here waits for its own answer.
        mutableRemoval.update { removal ->
            if (removal != null && !removal.removing && config.folders.none { it.id == removal.folder.id }) {
                null
            } else {
                removal
            }
        }
    }

    /** The list is shown as last read; only a list never read shows why. */
    private fun configUnread(detail: String?) {
        Log.w(TAG, "folder list re-read failed: $detail")
        mutableState.update { state ->
            if (state.loaded) state else state.copy(error = detail ?: "The core did not answer.")
        }
    }

    private fun statusesUnread(e: Exception) {
        Log.w(TAG, "folder statuses re-read failed: ${e.message}")
    }

    companion object {
        private const val TAG = "SyncdenFolders"

        val Factory = viewModelFactory {
            initializer { FolderListViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
