import Foundation
import Observation

/// App build version, read from the bundle's `CFBundleShortVersionString`.
/// Empty when running unbundled (`swift run`).
public enum AppInfo {
    public static let version: String =
        (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String) ?? ""
}

/// The app's version, for the Settings page.
@MainActor @Observable
public final class VersionStore {
    public var version = AppInfo.version

    public init() {}
}
