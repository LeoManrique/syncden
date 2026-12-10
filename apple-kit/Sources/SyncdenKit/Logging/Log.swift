import os

/// A log line's level, the three the apps write.
public enum LogLevel: Sendable {
    case info
    case warn
    case error
}

/// Where the log lines go: the macOS app's log file, the iPhone app's
/// unified log. Called from any thread.
public protocol LogSink: Sendable {
    func log(_ level: LogLevel, _ message: String)
}

/// The process-wide log entry points. Each app installs its sink at launch;
/// a line written before that is dropped.
public enum Log {
    private static let sink = OSAllocatedUnfairLock<(any LogSink)?>(initialState: nil)

    public static func install(_ sink: any LogSink) {
        self.sink.withLock { $0 = sink }
    }

    public static func info(_ message: String) { write(.info, message) }
    public static func warn(_ message: String) { write(.warn, message) }
    public static func error(_ message: String) { write(.error, message) }

    private static func write(_ level: LogLevel, _ message: String) {
        sink.withLock { $0 }?.log(level, message)
    }
}
