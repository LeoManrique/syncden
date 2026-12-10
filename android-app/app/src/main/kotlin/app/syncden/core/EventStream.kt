package app.syncden.core

import android.util.Log
import app.syncden.contract.ContractPolicy
import app.syncden.contract.DaemonHello
import app.syncden.contract.EventKind
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

/** One item of the feed the screens observe. */
sealed interface StreamEvent {
    /**
     * A core event, its payload still JSON: each screen decodes the ones it
     * reads. [id] is the bus id the core stamped on it, which the queue
     * orders against a snapshot's `head_id`.
     */
    data class Core(val kind: EventKind, val payload: JsonElement?, val id: ULong? = null) : StreamEvent {
        /** The payload as a [T], or `null` when it is absent or this build cannot read it. */
        fun <T> payloadAs(strategy: DeserializationStrategy<T>): T? = payload?.let { decodeOrNull(strategy, it) }
    }

    /**
     * Re-read every baseline: a run started, or events were dropped, or one
     * arrived that this build cannot read. Coalesced over
     * [ContractPolicy.streamResyncWindow].
     */
    data object Resync : StreamEvent
}

/**
 * The core's event feed: receives the frames on a core thread, and hands
 * them to the screens as [events].
 *
 * A run's first frame is its `daemon:hello`, which seeds the id run and asks
 * for a resync; after that every id must follow the last, and a jump means
 * frames were lost, which asks for a resync too.
 */
class EventStream : EventSink {
    // One thread, so the id run and the resync window need no locks.
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default.limitedParallelism(1))

    private val incoming = Channel<String>(BUFFERED_FRAMES, BufferOverflow.DROP_OLDEST)
    private val feed = MutableSharedFlow<StreamEvent>(extraBufferCapacity = BUFFERED_FRAMES)

    /** Subscribe before reading a baseline, or an event in between is missed. */
    val events: SharedFlow<StreamEvent> = feed.asSharedFlow()

    private val ids = IdRun()
    private var resyncWindowOpen = false
    private var resyncPending = false

    init {
        scope.launch {
            for (json in incoming) dispatch(json)
        }
    }

    /**
     * Called on a core thread: hand the frame over and return. When the
     * screens fall behind, the oldest frame is dropped, and the id run reports
     * the gap.
     */
    override fun onEvent(json: String) {
        incoming.trySend(json)
    }

    private suspend fun dispatch(json: String) {
        val envelope = decodeOrNull(Envelope.serializer(), json)
        if (envelope == null) {
            Log.w(TAG, "an event this build cannot read; resyncing")
            requestResync()
            return
        }
        if (envelope.type == EventKind.DaemonHello) {
            onHello(envelope.payload)
            return
        }
        if (envelope.id != null && ids.observe(envelope.id)) {
            requestResync()
        }
        feed.emit(StreamEvent.Core(envelope.type, envelope.payload, envelope.id))
    }

    private suspend fun onHello(payload: JsonElement?) {
        val hello = payload?.let { decodeOrNull(DaemonHello.serializer(), it) }
        if (hello != null) {
            ids.seed(hello.head_id)
            Log.i(TAG, "event stream live, core ${hello.version}")
        } else {
            Log.w(TAG, "malformed daemon:hello payload")
        }
        requestResync()
    }

    /**
     * The first request emits at once and opens the window; the ones inside
     * it collapse into one emit when it closes, so none goes unanswered.
     */
    private suspend fun requestResync() {
        if (resyncWindowOpen) {
            resyncPending = true
            return
        }
        resyncWindowOpen = true
        feed.emit(StreamEvent.Resync)
        scope.launch {
            delay(ContractPolicy.streamResyncWindow)
            resyncWindowOpen = false
            if (resyncPending) {
                resyncPending = false
                requestResync()
            }
        }
    }
}

/** The frame the core sends: the desktop SSE envelope without its framing. */
@Serializable
private data class Envelope(
    val id: ULong? = null,
    val type: EventKind,
    val payload: JsonElement? = null,
)

/** The ids of one run's frames: seeded by the hello, then each follows the last. */
private class IdRun {
    private var lastId = 0uL
    private var seeded = false

    fun seed(headId: ULong) {
        lastId = headId
        seeded = true
    }

    /** `true` when [id] skipped past the next expected one: frames were lost. */
    fun observe(id: ULong): Boolean {
        val next = if (lastId == ULong.MAX_VALUE) lastId else lastId + 1uL
        val gap = seeded && id > next
        lastId = id
        seeded = true
        return gap
    }
}

private fun <T> decodeOrNull(strategy: DeserializationStrategy<T>, json: String): T? =
    try {
        contractJson.decodeFromString(strategy, json)
    } catch (e: IllegalArgumentException) {
        null
    }

private fun <T> decodeOrNull(strategy: DeserializationStrategy<T>, json: JsonElement): T? =
    try {
        contractJson.decodeFromJsonElement(strategy, json)
    } catch (e: IllegalArgumentException) {
        null
    }

/** Frames held while the screens catch up: a sync burst, not a steady rate. */
private const val BUFFERED_FRAMES = 1024

private const val TAG = "SyncdenEvents"
