import Foundation
import Testing
@testable import SyncdenKit

/// A transport that answers every request, after `delay`, with the sync
/// activity it holds.
private final class ActivityTransport: IPCTransport, @unchecked Sendable {
    private let state: SyncState
    private let delay: Duration

    init(state: SyncState, delay: Duration) {
        self.state = state
        self.delay = delay
    }

    func send(_ request: IPCRequest) async throws -> IPCReply {
        try await Task.sleep(for: delay)
        return IPCReply(status: 200, body: Data(#"{"state":"\#(state.rawValue)"}"#.utf8))
    }
}

/// A started watch over a fresh bus, with short windows so a test settles in
/// milliseconds.
@MainActor
private func makeWatch(
    route: SyncState = .busy,
    routeDelay: Duration = .zero,
    running: Bool = true
) -> (SyncActivityWatch, EventBus) {
    let bus = EventBus()
    let watch = SyncActivityWatch(
        client: IPCClient(transport: ActivityTransport(state: route, delay: routeDelay)),
        bus: bus,
        isRunning: { running },
        idleQuiet: .milliseconds(50),
        stalledQuiet: .milliseconds(80)
    )
    watch.start()
    return (watch, bus)
}

/// Push a `sync:activity-changed` with `state`.
@MainActor
private func push(_ state: SyncState, on bus: EventBus) {
    let payload = Data(#"{"state":"\#(state.rawValue)"}"#.utf8)
    bus.dispatch(DaemonEvent(type: EventKind.syncActivityChanged.rawValue, payload: payload))
}

@MainActor
@Test func idleThatHoldsForItsWindowSettles() async {
    let (watch, bus) = makeWatch()
    push(.idle, on: bus)
    #expect(await watch.settled(within: .seconds(2)) == .idle)
}

@MainActor
@Test func stalledThatHoldsForItsWindowSettles() async {
    let (watch, bus) = makeWatch()
    push(.stalled, on: bus)
    #expect(await watch.settled(within: .seconds(2)) == .stalled)
}

@MainActor
@Test func stalledAtTheDeadlineCountsAsSettled() async {
    let (watch, bus) = makeWatch()
    push(.stalled, on: bus)
    #expect(await watch.settled(within: .milliseconds(30)) == .stalled)
}

@MainActor
@Test func busyNeverSettles() async {
    let (watch, bus) = makeWatch()
    push(.busy, on: bus)
    #expect(await watch.settled(within: .milliseconds(200)) == nil)
}

@MainActor
@Test func busyInsideTheIdleWindowStartsItAgain() async {
    let (watch, bus) = makeWatch()
    push(.idle, on: bus)
    let wait = Task { await watch.settled(within: .seconds(2)) }
    try? await Task.sleep(for: .milliseconds(20))
    push(.busy, on: bus)
    try? await Task.sleep(for: .milliseconds(100))
    #expect(watch.state == .busy)
    push(.idle, on: bus)
    #expect(await wait.value == .idle)
}

@MainActor
@Test func aCancelledWaitReturnsNothing() async {
    let (watch, bus) = makeWatch()
    push(.busy, on: bus)
    let wait = Task { await watch.settled(within: .seconds(5)) }
    try? await Task.sleep(for: .milliseconds(20))
    wait.cancel()
    #expect(await wait.value == nil)
}

@MainActor
@Test func aResyncReadsTheRoute() async {
    let (watch, bus) = makeWatch(route: .idle)
    bus.dispatch(DaemonEvent(type: EventBus.resyncEventName, payload: Data()))
    #expect(await watch.settled(within: .seconds(2)) == .idle)
}

@MainActor
@Test func aPushWinsOverAReadAnsweredAfterIt() async {
    let (watch, bus) = makeWatch(route: .idle, routeDelay: .milliseconds(100))
    bus.dispatch(DaemonEvent(type: EventBus.resyncEventName, payload: Data()))
    try? await Task.sleep(for: .milliseconds(20))
    push(.busy, on: bus)
    try? await Task.sleep(for: .milliseconds(250))
    #expect(watch.state == .busy)
}

@MainActor
@Test func anAnswerWithNoRunIsNotKept() {
    let (watch, bus) = makeWatch(running: false)
    push(.idle, on: bus)
    #expect(watch.state == nil)
}

@MainActor
@Test func aStoppingRunAnswersNothing() {
    let (watch, bus) = makeWatch()
    push(.idle, on: bus)
    watch.runStopping()
    #expect(watch.state == nil)
}
