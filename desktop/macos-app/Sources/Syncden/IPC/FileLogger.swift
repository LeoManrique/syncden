import Darwin
import Foundation
import SyncdenKit

/// The GUI's log file, beside the daemon's: rolled at boot past
/// `ContractPolicy.maxLogBytes`, every line mirrored to stderr in the daemon's
/// `tracing` format. Each line is one `write(2)` on an `O_APPEND` descriptor
/// behind a lock. When the file cannot be opened it logs to stderr alone.
final class FileLogger: LogSink, @unchecked Sendable {
    static let shared = FileLogger()

    private enum Sink {
        case file(FileHandle)
        case unavailable(String)
    }

    private static let target = "syncden-gui"

    private let lock = NSLock()
    private let file: FileHandle?

    private init() {
        let path = Paths.guiLog()
        let version = AppInfo.version.isEmpty ? "dev" : AppInfo.version
        switch Self.openForAppend(path) {
        case let .file(handle):
            file = handle
            log(.info, "Syncden GUI starting version=\(version) path=\(path.path)")
        case let .unavailable(reason):
            file = nil
            log(.warn, "Syncden GUI starting version=\(version); no log file (\(reason))")
        }
    }

    func log(_ level: LogLevel, _ message: String) {
        let line = "\(Self.timestamp()) \(Self.label(level)) \(Self.target): \(message)\n"
        let data = Data(line.utf8)
        lock.withLock {
            try? file?.write(contentsOf: data)
            try? FileHandle.standardError.write(contentsOf: data)
        }
    }

    /// Right-aligned to five columns, as `tracing` prints them.
    private static func label(_ level: LogLevel) -> String {
        switch level {
        case .info: " INFO"
        case .warn: " WARN"
        case .error: "ERROR"
        }
    }

    /// Creates the config dir (0700, like the daemon), runs the boot-time roll
    /// and opens the file with `O_APPEND`: `FileHandle(forWritingTo:)` opens
    /// without it, and a seek-then-write races another appender.
    private static func openForAppend(_ path: URL) -> Sink {
        let dir = path.deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(
                at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]
            )
        } catch {
            return .unavailable("create \(dir.path): \(error)")
        }
        rollAtBoot(path)
        let descriptor = Darwin.open(path.path, O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC, 0o600)
        let code = errno // read before anything else can overwrite it
        guard descriptor >= 0 else {
            return .unavailable("open \(path.path): \(String(cString: strerror(code)))")
        }
        return .file(FileHandle(fileDescriptor: descriptor, closeOnDealloc: true))
    }

    /// The contract's `roll_log_at_boot`: `rename(2)` replaces an earlier `.1`
    /// atomically, and any failure leaves the file in place to be appended to.
    private static func rollAtBoot(_ path: URL) {
        let attributes = try? FileManager.default.attributesOfItem(atPath: path.path)
        let size = (attributes?[.size] as? NSNumber)?.int64Value ?? 0
        guard size > Int64(ContractPolicy.maxLogBytes) else { return }
        _ = Darwin.rename(path.path, path.path + ".1")
    }

    /// UTC with microseconds, the way `tracing` prints it. Integer math on the
    /// realtime clock: Foundation's formatters stop at milliseconds.
    private static func timestamp() -> String {
        var now = timespec()
        clock_gettime(CLOCK_REALTIME, &now)
        var seconds = now.tv_sec
        var parts = tm()
        gmtime_r(&seconds, &parts)
        return String(
            format: "%04d-%02d-%02dT%02d:%02d:%02d.%06dZ",
            parts.tm_year + 1900, parts.tm_mon + 1, parts.tm_mday,
            parts.tm_hour, parts.tm_min, parts.tm_sec, Int32(now.tv_nsec / 1000)
        )
    }
}

extension Log {
    /// Opens the file, writes the startup line and sends every later line
    /// there.
    static func start() { install(FileLogger.shared) }
}
