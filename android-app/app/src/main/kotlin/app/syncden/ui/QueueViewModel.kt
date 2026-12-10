package app.syncden.ui

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.EventKind
import app.syncden.contract.PendingDownload
import app.syncden.contract.PendingDownloadsResponse
import app.syncden.contract.PendingUpload
import app.syncden.contract.PendingUploadsResponse
import app.syncden.contract.QueueStats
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

/** The Sync Queue as it shows: [loaded] is false until both lists were first read. */
data class QueueState(val loaded: Boolean = false, val lists: QueueLists = QueueLists())

/**
 * The Sync Queue's two lists: each read on every resync and `config:changed`,
 * then edited by per-row events ordered against the snapshot's `head_id`.
 * Every read runs in one collector. A failed read seats an empty list at
 * head 0, so a restarted core's events are not skipped as already held.
 */
class QueueViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow(QueueState())
    val state: StateFlow<QueueState> = mutableState.asStateFlow()

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events
                .onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
                .collect { event ->
                    when (event) {
                        StreamEvent.Resync -> refresh()
                        is StreamEvent.Core -> onCoreEvent(event)
                    }
                }
        }
    }

    private suspend fun onCoreEvent(event: StreamEvent.Core) {
        when (event.kind) {
            EventKind.ConfigChanged -> refresh()
            in UPLOAD_EVENTS -> onUploadEvent(event)
            in DOWNLOAD_EVENTS -> onDownloadEvent(event)
            EventKind.QueueStatsChanged -> onStats(event)
            else -> Unit
        }
    }

    private suspend fun onUploadEvent(event: StreamEvent.Core) {
        val row = event.payloadAs(PendingUpload.serializer()) ?: return refreshUploads()
        mutableState.update { it.copy(lists = it.lists.withUploadEvent(event.kind, event.id, row)) }
    }

    private suspend fun onDownloadEvent(event: StreamEvent.Core) {
        val row = event.payloadAs(PendingDownload.serializer()) ?: return refreshDownloads()
        mutableState.update { it.copy(lists = it.lists.withDownloadEvent(event.kind, event.id, row)) }
    }

    private suspend fun onStats(event: StreamEvent.Core) {
        val stats = event.payloadAs(QueueStats.serializer()) ?: return refresh()
        val lists = mutableState.value.lists
        if (stats.uploads.total != lists.uploads.rows.size.toLong()) refreshUploads()
        if (stats.downloads.total != lists.downloads.rows.size.toLong()) refreshDownloads()
    }

    private suspend fun refresh() {
        refreshUploads()
        refreshDownloads()
        mutableState.update { it.copy(loaded = true) }
    }

    private suspend fun refreshUploads() {
        val snapshot =
            try {
                core.ipc.uploadsPending()
            } catch (e: IpcException) {
                unread("uploads", e, PendingUploadsResponse(emptyList(), 0uL))
            } catch (e: CoreException) {
                unread("uploads", e, PendingUploadsResponse(emptyList(), 0uL))
            } catch (e: InternalException) {
                unread("uploads", e, PendingUploadsResponse(emptyList(), 0uL))
            }
        mutableState.update { state ->
            val uploads = state.lists.uploads.seated(snapshot.uploads, snapshot.head_id) { it.queueKey }
            state.copy(lists = state.lists.copy(uploads = uploads))
        }
    }

    private suspend fun refreshDownloads() {
        val snapshot =
            try {
                core.ipc.downloadsPending()
            } catch (e: IpcException) {
                unread("downloads", e, PendingDownloadsResponse(emptyList(), 0uL))
            } catch (e: CoreException) {
                unread("downloads", e, PendingDownloadsResponse(emptyList(), 0uL))
            } catch (e: InternalException) {
                unread("downloads", e, PendingDownloadsResponse(emptyList(), 0uL))
            }
        mutableState.update { state ->
            val downloads = state.lists.downloads.seated(snapshot.downloads, snapshot.head_id) { it.queueKey }
            state.copy(lists = state.lists.copy(downloads = downloads))
        }
    }

    /** A failed read is logged and read as [empty]. */
    private fun <T> unread(list: String, e: Exception, empty: T): T {
        Log.w(TAG, "pending $list read failed: ${e.message}")
        return empty
    }

    companion object {
        private const val TAG = "SyncdenQueue"

        /** The pushes that move an upload row. */
        val UPLOAD_EVENTS = setOf(
            EventKind.UploadQueued,
            EventKind.UploadStarted,
            EventKind.UploadFailed,
            EventKind.UploadCompleted,
            EventKind.UploadRemoved,
        )

        /** The pushes that move a download row. */
        val DOWNLOAD_EVENTS = setOf(
            EventKind.DownloadStarted,
            EventKind.DownloadFailed,
            EventKind.DownloadCompleted,
            EventKind.DownloadRemoved,
        )

        val Factory = viewModelFactory {
            initializer { QueueViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
