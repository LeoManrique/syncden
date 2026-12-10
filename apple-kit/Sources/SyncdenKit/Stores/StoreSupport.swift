import Foundation

// Decodes an event payload into the type a store expects. On failure it logs
// and returns nil; the caller then re-pulls its snapshot.
public func decode<T: Decodable>(_ type: T.Type, _ data: Data) -> T? {
    do {
        return try IPCClient.decoder.decode(T.self, from: data)
    } catch {
        Log.warn("IPC delta decode failed for \(T.self): \(error)")
        return nil
    }
}

/// The gating first load: retries an unreachable daemon until the contract's
/// deadline, and rethrows a daemon-side failure at once.
@MainActor
public func firstLoad<T>(_ read: () async throws -> T) async throws -> T {
    let deadline = Date().addingTimeInterval(ContractPolicy.firstLoadDeadline)
    while true {
        do {
            return try await read()
        } catch let error as IPCError where error.isUnreachable && Date() < deadline {
            try? await Task.sleep(nanoseconds: UInt64(ContractPolicy.firstLoadRetryInterval * 1_000_000_000))
        }
    }
}

/// The one field every per-folder event payload carries (a queue row, a
/// watch status).
struct FolderScoped: Decodable {
    let folder_id: String
}
