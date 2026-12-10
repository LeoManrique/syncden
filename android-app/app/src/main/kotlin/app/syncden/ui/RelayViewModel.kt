package app.syncden.ui

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.EventKind
import app.syncden.contract.RelayStatusInfo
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
import kotlinx.coroutines.launch

/**
 * The relay connection as the core reports it (`null` until first read):
 * read on every resync and on `auth:changed`, which moves it too, and
 * replaced by each `relay:status-changed`. A payload this build cannot read
 * falls back to a re-read, and a failed re-read keeps the last status;
 * only a status never read shows why ([unreadReason]).
 */
class RelayViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow<RelayStatusInfo?>(null)
    val state: StateFlow<RelayStatusInfo?> = mutableState.asStateFlow()

    private val mutableUnreadReason = MutableStateFlow<String?>(null)

    /** Why the status was never read; `null` once it was, or while the first read is out. */
    val unreadReason: StateFlow<String?> = mutableUnreadReason.asStateFlow()

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events
                .onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
                .collect { event ->
                    when {
                        event is StreamEvent.Resync -> refresh()
                        event is StreamEvent.Core && event.kind == EventKind.AuthChanged -> refresh()
                        event is StreamEvent.Core && event.kind == EventKind.RelayStatusChanged ->
                            event.payloadAs(RelayStatusInfo.serializer())?.let { mutableState.value = it } ?: refresh()
                    }
                }
        }
    }

    private suspend fun refresh() {
        try {
            mutableState.value = core.ipc.relay()
            mutableUnreadReason.value = null
        } catch (e: IpcException) {
            unread(e)
        } catch (e: CoreException) {
            unread(e)
        } catch (e: InternalException) {
            unread(e)
        }
    }

    private fun unread(e: Exception) {
        Log.w(TAG, "relay status read failed: ${e.message}")
        if (mutableState.value == null) mutableUnreadReason.value = e.message ?: PhoneCopy.NO_ANSWER
    }

    companion object {
        private const val TAG = "SyncdenRelay"

        val Factory = viewModelFactory {
            initializer { RelayViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
