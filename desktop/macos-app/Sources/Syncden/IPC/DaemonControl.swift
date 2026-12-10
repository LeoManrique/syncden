import Foundation
import SyncdenKit

/// Why a service attempt could not produce a daemon of this build. The
/// description is the detail the daemon-unavailable card shows.
enum DaemonStartFailure: Error, CustomStringConvertible {
    case binaryNotFound
    case launchFailed(String)
    case exitedDuringStartup(status: Int32, signalled: Bool)
    case spawnTimedOut(socket: String)

    var description: String {
        switch self {
        case .binaryNotFound:
            return "syncdend binary not found next to current executable or in PATH"
        case let .launchFailed(reason):
            return "spawn syncdend: \(reason)"
        case let .exitedDuringStartup(status, signalled):
            // Rust's `ExitStatus` wording: "exit status: N" or "signal: N".
            return "syncdend exited during startup (\(signalled ? "signal" : "exit status"): \(status))"
        case let .spawnTimedOut(socket):
            return "daemon spawn timed out (socket \(socket) never answered with version \(AppInfo.version))"
        }
    }
}

/// Daemon discovery, spawn and ensure-running. The GUI launches `syncdend` on
/// demand and the daemon outlives it. Every timing constant comes from
/// `ContractPolicy`.
enum DaemonControl {
    /// Ensures the daemon on `socket` is this bundle's build, shutting down one
    /// of another version and spawning the bundled one when needed. Returns a
    /// connected client, or why the daemon could not be reached or spawned.
    /// Detection is by version string, so a same-version rebuild is not caught.
    static func ensureRunning(socket: URL) async -> Result<IPCClient, DaemonStartFailure> {
        let client = IPCClient(transport: UnixSocketTransport(socket: socket))

        if let running = await pingVersion(client, timeout: ContractPolicy.spawnInitialPingTimeout) {
            if isCompatible(running) {
                return .success(client)
            }
            // A daemon of another build: retire it and wait for the socket to free.
            Log.info("retiring a daemon of another version before spawning ours running=\(running) ours=\(AppInfo.version)")
            await shutdown(client)
            await waitUntilDown(client, deadline: Date().addingTimeInterval(ContractPolicy.daemonStopDeadline))
        }

        let process: DetachedProcess
        do {
            process = try spawn(socket: socket)
        } catch {
            return .failure(error)
        }

        let deadline = Date().addingTimeInterval(ContractPolicy.spawnDeadline)
        while Date() < deadline {
            // Fail fast when the launched daemon has already exited.
            if let end = process.termination {
                return .failure(.exitedDuringStartup(status: end.status, signalled: end.signalled))
            }
            // Accept only our version: a stale instance may still hold the socket.
            if let version = await pingVersion(client, timeout: ContractPolicy.spawnPollPingTimeout),
               isCompatible(version) {
                return .success(client)
            }
            try? await Task.sleep(nanoseconds: UInt64(ContractPolicy.spawnPollInterval * 1_000_000_000))
        }
        // Left alive, a daemon that never answered would hold the
        // single-instance lock and make a Retry fail, so kill and reap it.
        process.kill()
        return .failure(.spawnTimedOut(socket: socket.path))
    }

    /// The contract's version handshake: a running daemon is compatible when
    /// this bundle has no version of its own (an unbundled dev run) or the
    /// daemon's version equals ours.
    static func isCompatible(_ runningVersion: String) -> Bool {
        let expected = AppInfo.version
        guard !expected.isEmpty else { return true }
        return runningVersion == expected
    }

    /// Returns the running daemon's version, or nil if unreachable.
    private static func pingVersion(_ client: IPCClient, timeout: TimeInterval) async -> String? {
        try? await client.pingVersion(timeout: timeout)
    }

    /// Polls until the daemon stops answering (it has released the socket so a
    /// fresh instance can bind it) or the deadline passes.
    private static func waitUntilDown(_ client: IPCClient, deadline: Date) async {
        while Date() < deadline {
            if await pingVersion(client, timeout: ContractPolicy.spawnPollPingTimeout) == nil { return }
            try? await Task.sleep(nanoseconds: UInt64(ContractPolicy.spawnPollInterval * 1_000_000_000))
        }
    }

    /// Locates the `syncdend` binary: next to the running executable, then on
    /// `PATH`.
    static func locateBinary() -> URL? {
        if let exe = Bundle.main.executableURL {
            let candidate = exe.deletingLastPathComponent().appendingPathComponent("syncdend")
            if Self.isRunnable(candidate) {
                return candidate
            }
        }
        if let path = ProcessInfo.processInfo.environment["PATH"] {
            for dir in path.split(separator: ":") {
                let candidate = URL(fileURLWithPath: String(dir)).appendingPathComponent("syncdend")
                if Self.isRunnable(candidate) {
                    return candidate
                }
            }
        }
        return nil
    }

    /// An executable file, not a directory of that name.
    private static func isRunnable(_ candidate: URL) -> Bool {
        var isDirectory: ObjCBool = false
        return FileManager.default.fileExists(atPath: candidate.path, isDirectory: &isDirectory)
            && !isDirectory.boolValue
            && FileManager.default.isExecutableFile(atPath: candidate.path)
    }

    /// Spawns `syncdend --socket <path>` as a `DetachedProcess`, so it outlives
    /// the GUI. Returns the child so the caller can detect an early exit;
    /// throws when the binary is missing or the launch fails.
    static func spawn(socket: URL) throws(DaemonStartFailure) -> DetachedProcess {
        guard let binary = locateBinary() else { throw .binaryNotFound }
        Log.info("spawning \(binary.path) --socket \(socket.path)")
        do {
            return try DetachedProcess.spawn(executable: binary, arguments: ["--socket", socket.path])
        } catch {
            throw .launchFailed(String(describing: error))
        }
    }

    /// Best-effort graceful daemon shutdown, used only to retire a daemon of
    /// another build at launch.
    static func shutdown(_ client: IPCClient) async {
        try? await client.shutdown()
    }
}
