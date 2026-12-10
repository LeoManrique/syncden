import AppKit
import Foundation
import SyncdenKit

/// A native open that was refused.
enum NativeError: Error, CustomStringConvertible {
    /// The URL is not a web address (`http(s)://`), the only kind handed to the
    /// browser.
    case notWeb(String)
    /// The URL carries whitespace or a shell-significant character.
    case unsafe(String)
    /// The system refused it, for example because no application handles the URL.
    case refused(String)

    var description: String {
        switch self {
        case let .notWeb(url): return "refusing to open non-http(s) URL: \(url)"
        case let .unsafe(url): return "refusing to open URL with unsafe characters: \(url)"
        case let .refused(url): return "the system could not open \(url)"
        }
    }
}

/// Native side effects: open a URL or a file in its default handler, and reveal
/// a file in Finder.
enum Native {
    /// The contract's unsafe URL characters plus whitespace.
    private static let unsafeURLCharacters =
        CharacterSet(charactersIn: ContractPolicy.urlUnsafeChars).union(.whitespacesAndNewlines)

    /// Opens an `http(s)://` URL in the default browser, or throws for another
    /// scheme, an unsafe character or a system refusal. The scheme is the
    /// lower-cased text before `://`, since Foundation's parse accepts
    /// `http:host`. The blocking launch runs on a global queue.
    static func openURL(_ urlString: String) async throws {
        guard let separator = urlString.range(of: "://"),
              ContractPolicy.urlAllowedSchemes.contains(urlString[..<separator.lowerBound].lowercased()) else {
            throw NativeError.notWeb(urlString)
        }
        guard urlString.rangeOfCharacter(from: unsafeURLCharacters) == nil else {
            throw NativeError.unsafe(urlString)
        }
        // Past both gates, a URL Foundation cannot parse is a system refusal.
        guard let url = URL(string: urlString) else { throw NativeError.refused(urlString) }
        let opened = await withCheckedContinuation { continuation in
            DispatchQueue.global().async { continuation.resume(returning: NSWorkspace.shared.open(url)) }
        }
        guard opened else { throw NativeError.refused(urlString) }
    }

    /// Opens a filesystem path in the default application, or throws
    /// `NativeError.refused` when the system would not (no handler, a missing
    /// file).
    static func openFile(_ path: String) async throws {
        let url = URL(fileURLWithPath: path)
        let opened = await withCheckedContinuation { continuation in
            DispatchQueue.global().async { continuation.resume(returning: NSWorkspace.shared.open(url)) }
        }
        guard opened else { throw NativeError.refused(path) }
    }

    /// Reveals and selects a file in Finder, like `open -R`. AppKit reports no
    /// failure, so it cannot fail.
    static func reveal(file: URL) {
        DispatchQueue.main.async {
            NSWorkspace.shared.activateFileViewerSelecting([file])
        }
    }

    /// Settings' Show logs: reveals the daemon's log, else the GUI's, else the
    /// config folder, so the click always shows something.
    static func revealLogs() {
        let logs = [Paths.daemonLog(), Paths.guiLog()]
        if let log = logs.first(where: { FileManager.default.fileExists(atPath: $0.path) }) {
            reveal(file: log)
        } else {
            DispatchQueue.main.async { NSWorkspace.shared.open(Paths.configDir()) }
        }
    }
}
