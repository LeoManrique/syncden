import Foundation
import Testing
@testable import SyncdenKit

/// The events a feed delivered, in delivery order.
@MainActor
private final class Received {
    var events: [DaemonEvent] = []

    var types: [String] { events.map(\.type) }
}

private func frame(_ json: String) -> Data {
    Data(json.utf8)
}

private func hello(head: UInt64) -> Data {
    frame(#"{"type":"daemon:hello","payload":{"version":"1.0.0","head_id":\#(head)}}"#)
}

private func configChanged(id: UInt64) -> Data {
    frame(#"{"id":\#(id),"type":"config:changed","payload":{"folders":[]}}"#)
}

/// Lets the tasks the feed queued on the main actor run.
@MainActor
private func settle() async {
    for _ in 0..<20 { await Task.yield() }
}

@Test func anEventAfterTheHelloIsGaplessFromTheHead() {
    var run = DaemonEventFeed.IDRun()
    run.seed(headID: 41)
    #expect(run.observe(42) == false)
    #expect(run.observe(44) == true)
}

@Test func aFirstEventDroppedFromAFreshDaemonIsAGap() {
    var run = DaemonEventFeed.IDRun()
    run.seed(headID: 0)
    #expect(run.observe(2) == true)
}

@Test func aStreamWithoutAHelloSeedsFromItsFirstEvent() {
    var run = DaemonEventFeed.IDRun()
    run.seed(headID: 10)
    run.reset()
    #expect(run.observe(3) == false)
    #expect(run.lastID == 3)
}

@MainActor
@Test func theHelloAsksForOneResyncAndEventsFollow() async {
    let received = Received()
    let feed = DaemonEventFeed { received.events.append($0) }
    feed.opened()
    feed.receive(hello(head: 5))
    feed.receive(configChanged(id: 6))
    await settle()
    #expect(received.types == [EventBus.resyncEventName, EventKind.configChanged.rawValue])
    #expect(received.events.last?.id == 6)
    #expect(feed.lastID == 6)
}

@MainActor
@Test func anEventThatSkipsAnIdAsksForAResync() async {
    let received = Received()
    let feed = DaemonEventFeed { received.events.append($0) }
    feed.receive(configChanged(id: 6))
    feed.receive(configChanged(id: 9))
    await settle()
    #expect(received.types == [EventKind.configChanged.rawValue, EventBus.resyncEventName, EventKind.configChanged.rawValue])
}

@MainActor
@Test func lostFramesAskForAResyncAndReseedFromTheNextEvent() async {
    let received = Received()
    let feed = DaemonEventFeed { received.events.append($0) }
    feed.receive(configChanged(id: 50))
    feed.framesLost()
    feed.receive(configChanged(id: 1))
    await settle()
    #expect(received.types == [EventKind.configChanged.rawValue, EventBus.resyncEventName, EventKind.configChanged.rawValue])
    #expect(feed.lastID == 1)
}

@MainActor
@Test func aHelloReachesTheApp() async {
    let seen = HelloSeen()
    let feed = DaemonEventFeed(onHello: { seen.record($0) }, onEvent: { _ in })
    feed.receive(hello(head: 7))
    #expect(seen.versions == ["1.0.0"])
}

@MainActor
@Test func aFrameThatIsNotAnEnvelopeIsDropped() async {
    let received = Received()
    let feed = DaemonEventFeed { received.events.append($0) }
    feed.receive(frame("not json"))
    feed.receive(frame(#"{"payload":{}}"#))
    await settle()
    #expect(received.events.isEmpty)
}

/// The hellos an app was shown, from the producer's thread.
private final class HelloSeen: @unchecked Sendable {
    private let lock = NSLock()
    private var seen: [String] = []

    func record(_ hello: DaemonHello?) {
        lock.withLock { seen.append(hello?.version ?? "malformed") }
    }

    var versions: [String] { lock.withLock { seen } }
}
