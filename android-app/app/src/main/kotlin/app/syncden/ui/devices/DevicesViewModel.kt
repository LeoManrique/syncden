package app.syncden.ui.devices

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.ContractPolicy
import app.syncden.contract.EventKind
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.core.StreamEvent
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.consumeEach
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.launch

/**
 * The account's devices from `GET /api/account/devices`, read on every
 * resync and when the configuration, the relay connection or the account
 * changes, and every [ContractPolicy.devicesPollInterval] while a page shows
 * them ([watch]). A failed read keeps the last list; [forget] drops it.
 */
class DevicesViewModel(private val core: CoreHost) : ViewModel() {
    private val mutableState = MutableStateFlow(Devices())
    val state: StateFlow<Devices> = mutableState.asStateFlow()

    private val wake = Channel<Unit>(Channel.CONFLATED)

    // The pages showing the devices now; the poll runs while there is one.
    private var watchers = 0
    private var poll: Job? = null

    // Moves at every [forget], so a read out then never lands.
    private var epoch = 0

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            core.events.events
                .onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
                .collect { event ->
                    if (event is StreamEvent.Resync || (event is StreamEvent.Core && event.kind in RELOADED_BY)) reload()
                }
        }
        viewModelScope.launch {
            wake.consumeEach { read() }
        }
    }

    /** A page showing the devices came on screen: read now, then on the poll. */
    fun watch() {
        watchers += 1
        if (poll != null) return
        poll = viewModelScope.launch {
            while (true) {
                reload()
                delay(ContractPolicy.devicesPollInterval)
            }
        }
    }

    /** A page showing the devices left the screen; the last one stops the poll. */
    fun unwatch() {
        watchers = (watchers - 1).coerceAtLeast(0)
        if (watchers > 0) return
        poll?.cancel()
        poll = null
    }

    /** Signed out: the account's devices are no longer this user's to show. */
    fun forget() {
        epoch += 1
        mutableState.value = Devices()
    }

    private fun reload() {
        wake.trySend(Unit)
    }

    private suspend fun read() {
        val asked = epoch
        try {
            val response = core.ipc.accountDevices()
            if (asked == epoch) mutableState.value = Devices(response.this_device_id, response.devices)
        } catch (e: IpcException) {
            unread(e)
        } catch (e: CoreException) {
            unread(e)
        } catch (e: InternalException) {
            unread(e)
        }
    }

    private fun unread(e: Exception) {
        Log.w(TAG, "devices read failed: ${e.message}")
    }

    companion object {
        private const val TAG = "SyncdenDevices"

        private val RELOADED_BY = setOf(EventKind.ConfigChanged, EventKind.RelayStatusChanged, EventKind.AuthChanged)

        val Factory = viewModelFactory {
            initializer { DevicesViewModel((this[APPLICATION_KEY] as SyncdenApp).core) }
        }
    }
}
