package app.syncden.ui

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.EventKind
import app.syncden.contract.FileEventInfo
import app.syncden.contract.FolderWatchStatus
import app.syncden.contract.PendingDownload
import app.syncden.contract.PendingUpload
import app.syncden.contract.SyncStats
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.core.StreamEvent
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.consumeEach
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** Every folder's files and bytes together. */
data class SummaryTotals(val files: Long, val size: Long)

/**
 * Every folder's files and bytes together, once each of [folderIds] has its
 * summary in [byFolder]; until then `null`, so the facts line counts the
 * folders alone and never a part of the total.
 */
fun summaryTotals(folderIds: List<String>, byFolder: Map<String, SyncStats>): SummaryTotals? {
    val summaries = folderIds.mapNotNull(byFolder::get)
    if (summaries.size != folderIds.size) return null
    return SummaryTotals(summaries.sumOf { it.total_files }, summaries.sumOf { it.total_size })
}

/**
 * Files, bytes and the last change of each folder Home lists, one aggregate
 * per folder over the local index (`GET /api/stats?folder=`), read again when
 * the folder's files, queue rows or watch change. A failed read keeps the last
 * summary. Reads go through one worker, so a burst of events folds into one pass.
 */
class SummaryViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow<Map<String, SyncStats>>(emptyMap())

    /** Each configured folder's summary, once its first read landed. */
    val state: StateFlow<Map<String, SyncStats>> = mutableState.asStateFlow()

    // The configured folders, in config order, as [follow] last handed them.
    private var folderIds: List<String> = emptyList()

    // The folders waiting for a read; the worker's next pass takes them.
    private val stale = mutableSetOf<String>()

    private val wake = Channel<Unit>(Channel.CONFLATED)

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events
                .onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
                .collect { onEvent(it) }
        }
        viewModelScope.launch {
            wake.consumeEach { readStale() }
        }
    }

    /**
     * Follow [ids], the configured folders: a folder no longer listed loses
     * its summary, and every listed one is read again.
     */
    fun follow(ids: List<String>) {
        if (ids == folderIds) return
        folderIds = ids
        mutableState.update { byFolder -> byFolder.filterKeys(ids::contains) }
        reload(ids)
    }

    private fun onEvent(event: StreamEvent) {
        when (event) {
            StreamEvent.Resync -> reload(folderIds)
            is StreamEvent.Core -> onCoreEvent(event)
        }
    }

    private fun onCoreEvent(event: StreamEvent.Core) {
        // A payload this build cannot read can't be narrowed to its folder, so every folder is read.
        val folderId =
            when (event.kind) {
                EventKind.ConfigChanged -> return reload(folderIds)
                EventKind.FileEvent -> event.payloadAs(FileEventInfo.serializer())?.sync_folder
                EventKind.UploadCompleted, EventKind.UploadRemoved ->
                    event.payloadAs(PendingUpload.serializer())?.folder_id
                EventKind.DownloadCompleted, EventKind.DownloadRemoved ->
                    event.payloadAs(PendingDownload.serializer())?.folder_id
                EventKind.FolderWatchStatusChanged -> event.payloadAs(FolderWatchStatus.serializer())?.folder_id
                else -> return
            }
        reload(if (folderId != null) listOf(folderId) else folderIds)
    }

    private fun reload(ids: List<String>) {
        if (ids.isEmpty()) return
        stale += ids
        wake.trySend(Unit)
    }

    private suspend fun readStale() {
        val ids = stale.filter(folderIds::contains)
        stale.clear()
        if (ids.isEmpty()) return
        val results = coroutineScope { ids.map { id -> async { id to read(id) } }.awaitAll() }
        // Filtered again after the round trip: a folder removed meanwhile goes, and its summary with it.
        val current = folderIds.toSet()
        mutableState.update { byFolder ->
            val kept = byFolder.filterKeys(current::contains)
            kept + results.mapNotNull { (id, stats) -> stats?.takeIf { id in current }?.let { id to it } }
        }
    }

    private suspend fun read(id: String): SyncStats? =
        try {
            core.ipc.stats(id)
        } catch (e: IpcException) {
            unread(id, e)
        } catch (e: CoreException) {
            unread(id, e)
        } catch (e: InternalException) {
            unread(id, e)
        }

    private fun unread(id: String, e: Exception): SyncStats? {
        Log.w(TAG, "summary of $id read failed: ${e.message}")
        return null
    }

    companion object {
        private const val TAG = "SyncdenSummary"

        val Factory = viewModelFactory {
            initializer { SummaryViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
