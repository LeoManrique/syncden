import Foundation
import os
import SyncdenCore
import SyncdenKit

/// The core's event callback. Frames arrive on a core thread and are handed,
/// in order, to the shared `DaemonEventFeed` by one consumer task. When it
/// falls behind, the oldest frames are dropped and the feed is told before the next one.
nonisolated final class CoreEventSink: EventSink {
    /// Frames held while the consumer catches up: a sync burst, not a steady
    /// rate.
    private static let bufferedFrames = 1024

    private let continuation: AsyncStream<String>.Continuation
    private let lost = OSAllocatedUnfairLock(initialState: false)

    init(feed: DaemonEventFeed) {
        let (frames, continuation) = AsyncStream.makeStream(
            of: String.self,
            bufferingPolicy: .bufferingNewest(Self.bufferedFrames)
        )
        self.continuation = continuation
        Task.detached { [lost] in
            for await json in frames {
                let framesWereLost = lost.withLock { wasLost in
                    defer { wasLost = false }
                    return wasLost
                }
                if framesWereLost { feed.framesLost() }
                feed.receive(Data(json.utf8))
            }
        }
    }

    /// Called on a core thread: queue the frame and return.
    func onEvent(json: String) throws {
        if case .dropped = continuation.yield(json) {
            lost.withLock { $0 = true }
        }
    }
}
