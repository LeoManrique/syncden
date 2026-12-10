import Foundation

/// Errors from the local IPC transport: `.api` is the daemon's non-2xx reply,
/// `.timeout` the request's deadline elapsing, `.transport` a failure to reach
/// the daemon, `.tooLarge` a reply past the contract's `ipcMaxBodyBytes`.
public enum IPCError: Error, CustomStringConvertible, Sendable {
    /// The daemon answered with a non-2xx. `message` is the contract's
    /// `ErrorResponse.error`, or `HTTP <status>` when the body is not that shape.
    case api(status: Int, message: String)
    case timeout
    case transport(String)
    case tooLarge

    public var description: String {
        switch self {
        case let .api(status, message): return "ipc: \(status) \(message)"
        case .timeout: return "ipc: request timed out"
        case let .transport(message): return "ipc transport: \(message)"
        case .tooLarge: return "ipc: response too large"
        }
    }

    /// Whether the daemon never answered (a timeout or a transport failure).
    public var isUnreachable: Bool {
        switch self {
        case .timeout, .transport: return true
        case .api, .tooLarge: return false
        }
    }

    /// What the user reads after "Couldn't <do>: ": the daemon's own sentence
    /// for a reply, fixed copy for the other cases.
    public var userDetail: String {
        switch self {
        case let .api(_, message): return message
        case .timeout: return Self.timedOutDetail
        case .transport: return Self.unreachableDetail
        case .tooLarge: return Self.tooLargeDetail
        }
    }

    public static let timedOutDetail = "the request timed out"
    public static let unreachableDetail = "the sync service isn't reachable"
    public static let tooLargeDetail = "the response was too large"

    /// `userDetail` for anything a call can throw: an `IPCError`'s, else the
    /// error's own text (a coder failure, which never happens on the wire).
    public static func userDetail(of error: Error) -> String {
        (error as? IPCError)?.userDetail ?? String(describing: error)
    }
}

/// The daemon's command surface the UI invokes, over the transport the app
/// brings. Request and response types and deadlines come from the generated
/// contract.
///
/// Error convention per method:
/// - **Reject** (`throws`): every mutation and most reads.
/// - **Resolve-with-empty** (non-throwing): returns a fallback value on
///   failure, for the polled status calls.
public final class IPCClient: Sendable {
    /// The generated types carry the wire's `snake_case` property names, so the
    /// coders apply no key conversion.
    public static let decoder = JSONDecoder()
    public static let encoder = JSONEncoder()

    private let transport: any IPCTransport

    public init(transport: any IPCTransport) {
        self.transport = transport
    }

    // MARK: - Core transport

    /// One request through the transport; a non-2xx reply becomes `.api`
    /// with the daemon's own message, parsed once here.
    private func send(
        _ method: IPCMethod,
        _ path: String,
        body: Data? = nil,
        timeout: TimeInterval = ContractPolicy.requestTimeout
    ) async throws -> Data {
        let reply = try await transport.send(IPCRequest(method: method, path: path, body: body, timeout: timeout))
        guard (200..<300).contains(reply.status) else {
            let body = String(data: reply.body, encoding: .utf8) ?? ""
            throw IPCError.api(status: reply.status, message: Self.daemonMessage(status: reply.status, body: body))
        }
        return reply.body
    }

    /// The contract's `ErrorResponse.error` out of a non-2xx body, or
    /// `HTTP <status>` (with the body logged) when it is not that shape.
    private static func daemonMessage(status: Int, body: String) -> String {
        if let parsed = try? decoder.decode(ErrorResponse.self, from: Data(body.utf8)) {
            return parsed.error
        }
        Log.warn("ipc: \(status) reply is not an ErrorResponse: \(body)")
        return "HTTP \(status)"
    }

    private func get<T: Decodable>(_ path: String) async throws -> T {
        let data = try await send(.get, path)
        return try Self.decoder.decode(T.self, from: data)
    }

    private func postDecode<T: Decodable>(_ path: String, timeout: TimeInterval = ContractPolicy.requestTimeout) async throws -> T {
        let data = try await send(.post, path, timeout: timeout)
        return try Self.decoder.decode(T.self, from: data)
    }

    private func callVoid(_ method: IPCMethod, _ path: String) async throws {
        _ = try await send(method, path)
    }

    private func sendVoid(_ method: IPCMethod, _ path: String, _ body: some Encodable) async throws {
        _ = try await send(method, path, body: try Self.encoder.encode(body))
    }

    /// `GET /api/ping`: the daemon's reported build version. Throws, so the
    /// caller can tell "unreachable" from "reachable but mismatched".
    public func pingVersion(timeout: TimeInterval) async throws -> String {
        let data = try await send(.get, ContractRoutes.ping, timeout: timeout)
        return try Self.decoder.decode(PingResponse.self, from: data).version
    }

    /// `POST /api/shutdown`: best-effort graceful daemon stop.
    public func shutdown() async throws {
        try await callVoid(.post, ContractRoutes.shutdown)
    }

    // MARK: - Path helpers (the contract crate's `routes` builders)

    /// RFC 3986 unreserved characters; every other byte is percent-encoded.
    private static let unreserved = CharacterSet(
        charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~"
    )

    private static func percentEncode(_ raw: String) -> String {
        raw.addingPercentEncoding(withAllowedCharacters: unreserved) ?? raw
    }

    /// `routes::folder_by_id`.
    private func folderByID(_ id: String) -> String {
        "\(ContractRoutes.folders)/\(Self.percentEncode(id))"
    }

    /// `routes::folder_action`.
    private func folderAction(_ id: String, _ action: String) -> String {
        "\(folderByID(id))/\(action)"
    }

    /// `routes::with_folder`: the query only when the filter is non-empty
    /// (absent or empty means "all folders" to the daemon).
    private func withFolder(_ base: String, _ folder: String) -> String {
        folder.isEmpty ? base : "\(base)?\(ContractRoutes.queryFolder)=\(Self.percentEncode(folder))"
    }

    /// `routes::events_recent`: the limit only when positive (the daemon then
    /// applies its default), the folder only when non-empty (otherwise every
    /// folder's rows).
    private func eventsRecent(limit: Int, folder: String) -> String {
        var query: [String] = []
        if limit > 0 { query.append("\(ContractRoutes.queryLimit)=\(limit)") }
        if !folder.isEmpty { query.append("\(ContractRoutes.queryFolder)=\(Self.percentEncode(folder))") }
        return query.isEmpty ? ContractRoutes.eventsRecent : "\(ContractRoutes.eventsRecent)?\(query.joined(separator: "&"))"
    }

    // MARK: - Config / folders (reject)

    public func getConfig() async throws -> ConfigResponse { try await get(ContractRoutes.config) }

    /// Every device on the account, this one first, each with the folders it
    /// syncs (the daemon reads the relay's device list).
    public func getAccountDevices() async throws -> AccountDevicesResponse { try await get(ContractRoutes.accountDevices) }

    /// Adds a folder with its own rules. The daemon refuses an invalid pattern.
    /// Without `replace` the rules join those another device already stores
    /// for the folder; with it they become its whole rules on every device.
    public func addFolder(id: String, path: String, description: String, rules: PatternRules, replace: Bool) async throws {
        try await sendVoid(.post, ContractRoutes.folders, AddFolderRequest(
            id: id, path: path, description: description,
            ignore: rules.ignore, mode: rules.mode, include: rules.include,
            replace: replace ? true : nil
        ))
    }

    /// A folder's stored rules, whether or not it is configured on this device.
    public func folderRules(id: String) async throws -> FolderRulesResponse {
        try await get(folderAction(id, ContractRoutes.folderActionRules))
    }

    /// Changes a folder's description, the one editable field.
    public func updateFolder(id: String, description: String) async throws {
        try await sendVoid(.patch, folderByID(id), UpdateFolderRequest(description: description))
    }

    public func removeFolder(id: String) async throws {
        try await callVoid(.delete, folderByID(id))
    }

    /// Makes `rules` a folder's whole rules. The daemon drops blank lines and
    /// refuses the whole save when one pattern is invalid.
    public func replaceFolderRules(folderId: String, rules: PatternRules) async throws {
        try await sendVoid(.put, ContractRoutes.configIgnore, IgnoreListRequest(
            folder_id: folderId, patterns: rules.ignore, mode: rules.mode, include: rules.include
        ))
    }

    /// Makes `patterns`, in order, the whole global skip list, which has no
    /// mode and no include list (those keys and the folder's are omitted on
    /// the wire). Blank lines are handled as in `replaceFolderRules`.
    public func replaceGlobalIgnore(patterns: [String]) async throws {
        try await sendVoid(.put, ContractRoutes.configIgnore, IgnoreListRequest(
            folder_id: nil, patterns: patterns, mode: nil, include: nil
        ))
    }

    /// The resolve-with-empty calls' one swallow point: a failure is logged and
    /// answers with `fallback`.
    private func orFallback<T>(_ what: String, _ fallback: T, _ read: () async throws -> T) async -> T {
        do {
            return try await read()
        } catch {
            Log.warn("\(what): \(error)")
            return fallback
        }
    }

    // MARK: - Watch statuses (resolve-with-empty)

    public func getAllFolderWatchStatuses() async -> [FolderWatchStatus] {
        await orFallback("folder statuses", []) {
            let resp: FolderWatchStatusesResponse = try await get(ContractRoutes.folderStatuses)
            return resp.statuses
        }
    }

    // MARK: - Files (reject)

    public func getTrackedFiles(_ folder: String) async throws -> [TrackedFile] {
        let resp: FilesResponse = try await get(withFolder(ContractRoutes.files, folder))
        return resp.files
    }

    public func getSyncStats(_ folder: String) async throws -> SyncStats {
        let resp: StatsResponse = try await get(withFolder(ContractRoutes.stats, folder))
        return resp.stats
    }

    // MARK: - Remote state (reject)

    /// What this device last sent or received of each file, for the file
    /// inspector.
    public func getRemoteFiles(_ folder: String) async throws -> RemoteFilesResponse {
        try await get(withFolder(ContractRoutes.filesRemote, folder))
    }

    public func deleteRemoteFile(fileIdentityId: String, syncFolder: String) async throws {
        try await sendVoid(.delete, ContractRoutes.filesRemote,
                           DeleteRemoteFileRequest(file_identity_id: fileIdentityId, sync_folder: syncFolder))
    }

    // MARK: - Activity (reject)

    /// The newest `limit` Activity rows of every folder, or only `folder`'s.
    public func getRecentEvents(limit: Int, folder: String?) async throws -> [FileEventInfo] {
        let resp: RecentEventsResponse = try await get(eventsRecent(limit: limit, folder: folder ?? ""))
        return resp.events
    }

    /// Empties the Activity ring, or only `folder`'s rows.
    public func clearEvents(folder: String?) async throws {
        try await callVoid(.post, withFolder(ContractRoutes.eventsClear, folder ?? ""))
    }

    // MARK: - Queue (resolve-with-empty)

    /// The outbound queue with the bus `head_id` it was read at. A failure
    /// resolves to an empty list at head 0.
    public func getPendingUploads() async -> PendingUploadsResponse {
        await orFallback("pending uploads", PendingUploadsResponse(uploads: [], head_id: 0)) {
            try await get(ContractRoutes.uploadsPending)
        }
    }

    /// The inbound half of the queue, the same resolve-with-empty convention
    /// as the uploads.
    public func getPendingDownloads() async -> PendingDownloadsResponse {
        await orFallback("pending downloads", PendingDownloadsResponse(downloads: [], head_id: 0)) {
            try await get(ContractRoutes.downloadsPending)
        }
    }

    // MARK: - Pause / resume (reject)

    /// Rejects as `resumeFolder` does: an unknown folder is a 500.
    public func pauseFolder(folderId: String) async throws {
        try await callVoid(.post, folderAction(folderId, ContractRoutes.folderActionPause))
    }

    public func resumeFolder(folderId: String) async throws {
        try await callVoid(.post, folderAction(folderId, ContractRoutes.folderActionResume))
    }

    // MARK: - Sync passes and activity

    /// Asks the folder for a pass: a rescan and a pull of its remote changes.
    /// Answers once the pass is queued, so the core reads busy from then on
    /// until it ends. A paused folder is a 409, an unknown one a 500.
    public func syncFolder(folderId: String) async throws {
        try await callVoid(.post, folderAction(folderId, ContractRoutes.folderActionSync))
    }

    /// Whether the core has sync work it can do right now.
    public func getSyncActivity() async throws -> SyncActivity { try await get(ContractRoutes.syncActivity) }

    // MARK: - Auth and relay status (reject)

    /// Long-blocking: the daemon runs the Google OAuth loopback flow and holds
    /// the request open until the callback arrives or its own timeout ends it.
    /// The client deadline is `ContractPolicy.loginDeadline`.
    public func login() async throws -> LoginResponse {
        try await postDecode(ContractRoutes.authLogin, timeout: ContractPolicy.loginDeadline)
    }

    /// Ends the in-flight login, so `login()` returns `cancelled: true`. A
    /// no-op when nothing is in flight; throws only when the daemon is unreachable.
    public func cancelLogin() async throws { try await callVoid(.post, ContractRoutes.authLoginCancel) }

    /// Starts an app's sign-in: the OAuth client to ask Google for an ID
    /// token, and the nonce the token must carry.
    public func idTokenChallenge() async throws -> IdTokenChallenge {
        try await postDecode(ContractRoutes.authIdTokenChallenge)
    }

    /// Finishes an app's sign-in with the ID token Google issued for the
    /// challenge. The answer carries `auth`, or `device_limit` when the
    /// account has no room for this device. Deadline: `idTokenSignInDeadline`.
    public func signInWithIdToken(_ request: IdTokenSignIn) async throws -> LoginResponse {
        let data = try await send(
            .post,
            ContractRoutes.authIdToken,
            body: try Self.encoder.encode(request),
            timeout: ContractPolicy.idTokenSignInDeadline
        )
        return try Self.decoder.decode(LoginResponse.self, from: data)
    }

    public func logout() async throws { try await callVoid(.post, ContractRoutes.authLogout) }

    /// The relay connection and sign-in status. Throws, since a failed read is
    /// not a signed-out status.
    public func getRelayStatus() async throws -> RelayStatusInfo { try await get(ContractRoutes.relay) }

    // MARK: - Autostart (launch-at-login; daemon-owned preference + OS registration)

    /// The launch-at-login preference, or `nil` (unknown) when the read fails.
    public func getAutostart() async -> Bool? {
        await orFallback("autostart", Bool?.none) {
            let info: AutostartInfo = try await get(ContractRoutes.autostart)
            return info.enabled
        }
    }

    public func setAutostart(_ enabled: Bool) async throws {
        try await sendVoid(.patch, ContractRoutes.autostart, AutostartUpdateRequest(enabled: enabled))
    }

    /// The dashboard page `path` under `relayURL` (the managed relay when it
    /// is empty), with trailing slashes trimmed from the base.
    public static func dashboardURL(relayURL: String, path: String) -> String {
        var base = Substring(relayURL.isEmpty ? ContractPolicy.managedRelayUrl : relayURL)
        while base.hasSuffix("/") { base = base.dropLast() }
        return base + path
    }

    // MARK: - Billing (reject)

    /// The account's plan and usage.
    public func getBillingMe() async throws -> BillingMeResponse { try await get(ContractRoutes.billingMe) }

}
