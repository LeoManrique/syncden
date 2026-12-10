import os
import SyncdenKit

/// The app's log lines in the unified log, under the core's subsystem. Each
/// level goes out one log type higher (info as notice) so the log store keeps
/// it, and messages are public.
nonisolated struct UnifiedLogSink: LogSink {
    private let logger = Logger(subsystem: "app.syncden", category: "app")

    func log(_ level: LogLevel, _ message: String) {
        switch level {
        case .info: logger.notice("\(message, privacy: .public)")
        case .warn: logger.error("\(message, privacy: .public)")
        case .error: logger.fault("\(message, privacy: .public)")
        }
    }
}
