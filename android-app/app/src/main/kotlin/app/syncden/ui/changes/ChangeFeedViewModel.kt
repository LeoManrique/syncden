package app.syncden.ui.changes

import android.util.Log
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.syncden.SyncdenApp
import app.syncden.contract.ContractCopy
import app.syncden.contract.ContractPolicy
import app.syncden.contract.EventKind
import app.syncden.contract.FileEventInfo
import app.syncden.core.CoreException
import app.syncden.core.CoreHost
import app.syncden.core.InternalException
import app.syncden.core.IpcException
import app.syncden.core.StreamEvent
import app.syncden.ui.PhoneCopy
import app.syncden.ui.fillCopy
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** A change list: the feed, and Activity's Clear while it is out ([clearing]) and why it last failed. */
data class ChangeFeedState(
    val feed: ChangeFeed = ChangeFeed(),
    val clearing: Boolean = false,
    val clearError: String? = null,
)

/** What the user asked of the feed, handled in turn with the core's events. */
private sealed interface FeedCommand {
    data class Show(val folder: String?) : FeedCommand

    data object TogglePaused : FeedCommand

    data object Clear : FeedCommand

    data object Retry : FeedCommand

    data object Reread : FeedCommand
}

/**
 * A list of file changes: the ring read on every resync unless paused, and
 * each `file:event` of the feed's folder put on top. The core's events and the
 * user's commands run in one collector, in the order they came, so a read
 * never lands over a later Clear or filter change.
 */
class ChangeFeedViewModel(private val core: CoreHost, folder: String?) : ViewModel() {
    private val mutableState = MutableStateFlow(ChangeFeedState(feed = ChangeFeed(folder = folder)))
    val state: StateFlow<ChangeFeedState> = mutableState.asStateFlow()

    private val commands = Channel<FeedCommand>(Channel.UNLIMITED)

    init {
        viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) {
            val events = core.events.events.onSubscription { if (core.isRunning) emit(StreamEvent.Resync) }
            merge(events, commands.receiveAsFlow()).collect { item ->
                when {
                    item is FeedCommand -> onCommand(item)
                    item is StreamEvent.Resync -> if (!feed.paused) refresh()
                    item is StreamEvent.Core && item.kind == EventKind.FileEvent -> onFileEvent(item)
                }
            }
        }
    }

    private val feed: ChangeFeed get() = mutableState.value.feed

    /** Show [folder]'s changes, or every folder's with `null`. */
    fun show(folder: String?) {
        commands.trySend(FeedCommand.Show(folder))
    }

    /** Pause, or resume and re-read the ring, which holds whatever arrived meanwhile. */
    fun togglePaused() {
        commands.trySend(FeedCommand.TogglePaused)
    }

    /** Empty the feed's folder's rows in the ring, or every folder's; ignored while one is out. */
    fun clear() {
        if (mutableState.value.clearing) return
        mutableState.update { it.copy(clearing = true, clearError = null) }
        commands.trySend(FeedCommand.Clear)
    }

    /** Read again after the first read failed. */
    fun retry() {
        commands.trySend(FeedCommand.Retry)
    }

    /**
     * Read again as the feed shows again, since a Clear made elsewhere
     * publishes no event. Nothing before the first read, nor while paused.
     */
    fun reread() {
        commands.trySend(FeedCommand.Reread)
    }

    private suspend fun onCommand(command: FeedCommand) {
        when (command) {
            is FeedCommand.Show -> if (command.folder != feed.folder) {
                mutableState.update { it.copy(feed = it.feed.showing(command.folder), clearError = null) }
                refresh()
            }
            FeedCommand.TogglePaused ->
                if (feed.paused) {
                    mutableState.update { it.copy(feed = it.feed.resumed()) }
                    refresh()
                } else {
                    mutableState.update { it.copy(feed = it.feed.pausedFeed()) }
                }
            FeedCommand.Clear -> clearNow()
            FeedCommand.Retry -> {
                mutableState.update { it.copy(feed = it.feed.copy(failed = false)) }
                refresh()
            }
            FeedCommand.Reread -> if (feed.loaded && !feed.paused) refresh()
        }
    }

    /** The list empties only once the core emptied the ring; a failure keeps it and says why. */
    private suspend fun clearNow() {
        val error =
            try {
                core.ipc.clearEvents(feed.folder)
                null
            } catch (e: IpcException) {
                notCleared(e)
            } catch (e: CoreException) {
                notCleared(e)
            } catch (e: InternalException) {
                notCleared(e)
            }
        mutableState.update {
            if (error == null) {
                it.copy(feed = it.feed.cleared(), clearing = false)
            } else {
                it.copy(clearing = false, clearError = error)
            }
        }
    }

    private suspend fun onFileEvent(event: StreamEvent.Core) {
        val info = event.payloadAs(FileEventInfo.serializer())
        when {
            info != null -> mutableState.update { it.copy(feed = it.feed.arrived(info)) }
            feed.paused -> mutableState.update { it.copy(feed = it.feed.counted()) }
            else -> refresh()
        }
    }

    private suspend fun refresh() {
        try {
            val recent = core.ipc.eventsRecent(ContractPolicy.activityRingCap, feed.folder)
            mutableState.update { it.copy(feed = it.feed.read(recent.events)) }
        } catch (e: IpcException) {
            unread(e)
        } catch (e: CoreException) {
            unread(e)
        } catch (e: InternalException) {
            unread(e)
        }
    }

    private fun unread(e: Exception) {
        Log.w(TAG, "changes of ${feed.folder ?: "every folder"} read failed: ${e.message}")
        mutableState.update { it.copy(feed = it.feed.unread()) }
    }

    private fun notCleared(e: Exception): String {
        Log.w(TAG, "changes clear failed: ${e.message}")
        return fillCopy(ContractCopy.activityClearFailed, "detail" to (e.message ?: PhoneCopy.NO_ANSWER))
    }

    companion object {
        private const val TAG = "SyncdenChanges"

        /** A feed of [folder]'s changes, or every folder's with `null`. */
        fun factory(folder: String?) = viewModelFactory {
            initializer { ChangeFeedViewModel((this[APPLICATION_KEY] as SyncdenApp).core, folder) }
        }
    }
}
