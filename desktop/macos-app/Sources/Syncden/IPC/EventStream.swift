import AsyncHTTPClient
import Foundation
import SyncdenKit

extension EventBus {
    /// Synthetic event the stream fans out when the daemon answering it is
    /// not this build's (`daemon:hello` carried another version). The payload
    /// is a `VersionMismatch`.
    nonisolated static let versionMismatchEventName = "daemon:version-mismatch"
}

/// The daemon's event stream over the socket: reads `GET /api/events` and
/// hands each frame to the shared `DaemonEventFeed`. It resumes with
/// `Last-Event-ID`, reconnects on the contract's jittered, bounded ladder, and
/// relies on the transport's idle timeout to end a silent stream.
///
/// Each `daemon:hello` reseeds the feed, marks the stream live for the ladder
/// and checks the daemon's version against this bundle's.
final class EventStream: @unchecked Sendable {
    private let transport: UnixSocketTransport
    private let onEvent: DaemonEventFeed.Handler
    /// Lazy: its hello hook captures `self`. First touched by the stream
    /// task, the only one that uses it.
    private lazy var feed = DaemonEventFeed(onHello: { [unowned self] hello in onHello(hello) }, onEvent: onEvent)
    private var task: Task<Void, Never>?
    /// Attempts since the last stable stream: the reconnect ladder's rung.
    private var attempt = 0
    /// When the current stream came live (its hello), if it did: a stream
    /// that stayed live for `sseStableAfter` puts the ladder back at its foot
    /// when it ends; a shorter one leaves it where it is, so a daemon that
    /// greets and closes in a loop is backed off like one that is down.
    private var liveSince: ContinuousClock.Instant?
    /// Whether a stream opened since the last one ended, so each loss is logged
    /// once rather than on every reconnect attempt. Touched only from the
    /// stream task.
    private var live = false

    init(transport: UnixSocketTransport, onEvent: @escaping DaemonEventFeed.Handler) {
        self.transport = transport
        self.onEvent = onEvent
    }

    func start() {
        task = Task { [weak self] in
            await self?.loop()
        }
    }

    private func loop() async {
        while !Task.isCancelled {
            // A stream ends by an error (the socket dropped) or cleanly (the
            // daemon closed its body on shutdown); both are a loss to reconnect
            // from, logged once per loss.
            var ended: Error?
            do {
                try await streamOnce()
            } catch {
                ended = error
            }
            if let since = liveSince, ContinuousClock.now - since >= .seconds(ContractPolicy.sseStableAfter) {
                attempt = 0
            }
            liveSince = nil
            let delay = Self.reconnectDelay(attempt: attempt)
            attempt += 1
            if live, !Task.isCancelled {
                live = false
                Log.warn("event stream ended\(ended.map { ": \($0)" } ?? ""); reconnecting in \(String(format: "%.1f", delay))s")
            }
            try? await Task.sleep(for: .seconds(delay))
        }
    }

    /// The delay before reconnect attempt `attempt` (0-based since the last
    /// live stream): equal jitter in `[ceiling/2, ceiling]`, where the ceiling is
    /// `min(sseReconnectBackoffMax, sseReconnectBackoff · 2^attempt)`. `fraction`
    /// is the jitter sample; anything outside `[0, 1]`, NaN included, lands mid-range.
    static func reconnectDelay(attempt: Int, fraction: Double = .random(in: 0...1)) -> TimeInterval {
        let rung = Double(min(max(attempt, 0), 30))
        let ceiling = min(ContractPolicy.sseReconnectBackoffMax, ContractPolicy.sseReconnectBackoff * pow(2, rung))
        let half = ceiling / 2
        let clamped = fraction.isFinite ? min(max(fraction, 0), 1) : 0.5
        return half + half * clamped
    }

    /// One connection: opened, then read until it ends. The transport's idle
    /// timeout is rethrown as a transport error naming `SSE_IDLE_TIMEOUT`.
    private func streamOnce() async throws {
        do {
            feed.opened()
            let response = try await transport.openEventStream(lastID: feed.lastID)
            live = true
            try await read(response)
        } catch let error as HTTPClientError where error == .readTimeout {
            throw IPCError.transport("no frame for \(Int(ContractPolicy.sseIdleTimeout))s (SSE_IDLE_TIMEOUT)")
        }
    }

    private func read(_ response: HTTPClientResponse) async throws {
        var pending: [UInt8] = []
        var dataBuf: [UInt8] = []

        for try await chunk in response.body {
            var buffer = chunk
            guard let bytes = buffer.readBytes(length: buffer.readableBytes) else { continue }
            pending.append(contentsOf: bytes)

            while let newline = pending.firstIndex(of: 0x0A) {
                var line = Array(pending[pending.startIndex..<newline])
                pending.removeSubrange(pending.startIndex...newline)
                if line.last == 0x0D { line.removeLast() }
                process(line: line, dataBuf: &dataBuf)
            }
        }
    }

    /// The envelope repeats the frame's `id:` line, so only the data lines
    /// are kept; `id:`, `event:`, `retry:` and anything else are ignored.
    private func process(line: [UInt8], dataBuf: inout [UInt8]) {
        if line.isEmpty {
            if !dataBuf.isEmpty { feed.receive(Data(dataBuf)) }
            dataBuf.removeAll(keepingCapacity: true)
            return
        }
        if line.first == 0x3A { return } // ':' comment

        if let rest = strip(prefix: "data:", from: line) {
            dataBuf.append(contentsOf: trimASCII(rest))
        }
    }

    /// A hello marks the stream live for the ladder and is checked against
    /// this build. A mismatch means the daemon was swapped under the running
    /// app, so it fans out `daemon:version-mismatch` and the UI offers Relaunch.
    private func onHello(_ hello: DaemonHello?) {
        liveSince = .now
        guard let hello, !DaemonControl.isCompatible(hello.version) else { return }
        Log.warn("event stream from daemon \(hello.version) but this app is \(AppInfo.version); relaunch to respawn")
        let mismatch = VersionMismatch(daemon: hello.version, gui: AppInfo.version)
        dispatchSynthetic(EventBus.versionMismatchEventName,
                          payload: (try? JSONEncoder().encode(mismatch)) ?? Data())
    }

    /// Deliver a host-made event over the bus. Hops to the main actor like the
    /// real dispatch (the @Observable stores are main-actor isolated).
    private func dispatchSynthetic(_ name: String, payload: Data) {
        Task { @MainActor [onEvent] in
            onEvent(DaemonEvent(type: name, payload: payload))
        }
    }

    private func strip(prefix: String, from line: [UInt8]) -> ArraySlice<UInt8>? {
        let bytes = Array(prefix.utf8)
        guard line.count >= bytes.count, Array(line.prefix(bytes.count)) == bytes else { return nil }
        return line[(line.startIndex + bytes.count)...]
    }

    private func trimASCII(_ slice: ArraySlice<UInt8>) -> [UInt8] {
        let isSpace: (UInt8) -> Bool = { $0 == 0x20 || $0 == 0x09 || $0 == 0x0D || $0 == 0x0A }
        var bytes = Array(slice)
        while let first = bytes.first, isSpace(first) { bytes.removeFirst() }
        while let last = bytes.last, isSpace(last) { bytes.removeLast() }
        return bytes
    }
}
