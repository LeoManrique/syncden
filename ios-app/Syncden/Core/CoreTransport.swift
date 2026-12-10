import Foundation
import os
import SyncdenCore
import SyncdenKit

/// The IPC routes answered in process by the core's own router. A call waits
/// for a running core (`coreReady`); the request's deadline covers the wait and
/// the call, and a reply that arrives after it is dropped.
nonisolated struct CoreTransport: IPCTransport {
    /// Returns once the core can take a call.
    let coreReady: @Sendable () async -> Void

    func send(_ request: IPCRequest) async throws -> IPCReply {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<IPCReply, any Error>) in
            let pending = OSAllocatedUnfairLock<CheckedContinuation<IPCReply, any Error>?>(initialState: continuation)
            let answer: @Sendable (Result<IPCReply, any Error>) -> Void = { result in
                let waiting = pending.withLock { waiting in
                    defer { waiting = nil }
                    return waiting
                }
                waiting?.resume(with: result)
            }

            let deadline = Task {
                try await Task.sleep(for: .seconds(request.timeout))
                answer(.failure(IPCError.timeout))
            }
            Task { [coreReady] in
                await coreReady()
                guard pending.withLock({ $0 != nil }) else { return }
                let result: Result<IPCReply, any Error>
                do {
                    let response = try await ipcCall(
                        method: request.method.rawValue,
                        path: request.path,
                        body: request.body ?? Data()
                    )
                    result = .success(IPCReply(status: Int(response.status), body: response.body))
                } catch {
                    result = .failure(Self.ipcError(error))
                }
                deadline.cancel()
                answer(result)
            }
        }
    }

    /// The core's refusal as the client's error class: a stopped run is a
    /// transport error, and a request the router refused is a 400 with its reason.
    private static func ipcError(_ error: any Error) -> IPCError {
        switch error {
        case CoreError.ReplyTooLarge:
            return .tooLarge
        case let CoreError.CallRejected(message):
            return .api(status: 400, message: message)
        case let CoreError.NotRunning(message):
            return .transport(message)
        default:
            return .transport(String(describing: error))
        }
    }
}
