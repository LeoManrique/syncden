import Foundation
import SyncdenKit

/// The result of `Updater.checkForUpdate`: whether a newer release is
/// available, and its version.
struct UpdateInfo {
    var available = false
    var version = ""
}

/// Check-and-notify updater: queries GitHub's latest release and reports
/// "unavailable" on any error. It never installs; the app offers
/// `ContractPolicy.installCommand`.
enum Updater {
    private struct GithubRelease: Decodable {
        var tagName: String = ""
        var assets: [ReleaseAsset] = []
        enum CodingKeys: String, CodingKey {
            case tagName = "tag_name"
            case assets
        }
    }

    private struct ReleaseAsset: Decodable {
        var name: String = ""
    }

    static func checkForUpdate(current: String) async -> UpdateInfo {
        guard let release = await fetch() else { return UpdateInfo() }
        let latest = release.tagName.hasPrefix("v") ? String(release.tagName.dropFirst()) : release.tagName
        guard isNewer(latest: latest, current: current) else { return UpdateInfo() }
        guard hasArtifactForHost(release: release, version: latest) else { return UpdateInfo() }
        return UpdateInfo(available: true, version: latest)
    }

    /// Whether the release carries a build this host can install. Each platform
    /// uploads onto the shared tag separately, so a release can exist before
    /// this host's artifact does.
    private static func hasArtifactForHost(release: GithubRelease, version: String) -> Bool {
        let prefix = artifactPrefix(version: version)
        return release.assets.contains { $0.name.hasPrefix(prefix) }
    }

    /// The leading `Syncden-<version>-macOS-<arch>` of this host's artifact
    /// name. A prefix, so it holds however the archive is packaged.
    private static func artifactPrefix(version: String) -> String {
        #if arch(arm64)
        let arch = "arm64"
        #else
        let arch = "amd64"
        #endif
        return "Syncden-\(version)-macOS-\(arch)"
    }

    /// The endpoint and its deadline are the generated contract policy.
    private static func fetch() async -> GithubRelease? {
        guard let url = URL(string: ContractPolicy.releasesLatestUrl) else { return nil }
        var request = URLRequest(url: url)
        request.timeoutInterval = ContractPolicy.updateHttpTimeout
        request.setValue("application/vnd.github.v3+json", forHTTPHeaderField: "Accept")
        request.setValue("Syncden", forHTTPHeaderField: "User-Agent")
        guard
            let (data, response) = try? await URLSession.shared.data(for: request),
            let http = response as? HTTPURLResponse,
            (200..<300).contains(http.statusCode)
        else { return nil }
        return try? JSONDecoder().decode(GithubRelease.self, from: data)
    }

    /// Three-part numeric compare; strictly-greater wins, so an up-to-date
    /// build goes quiet. A version neither side can parse is never "newer".
    private static func isNewer(latest: String, current: String) -> Bool {
        guard let latestParts = parse(latest), let currentParts = parse(current) else { return false }
        for index in 0..<3 where latestParts[index] != currentParts[index] {
            return latestParts[index] > currentParts[index]
        }
        return false
    }

    /// Parses exactly three non-negative numeric parts, or `nil`. Strict, so a
    /// pre-release or build tag such as `0.7.0-beta.1` never compares.
    private static func parse(_ version: String) -> [Int]? {
        let parts = version.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3 else { return nil }
        let numbers = parts.compactMap { Int($0) }
        // Swift's `Int` accepts a leading `-`, which a version part may not carry.
        guard numbers.count == 3, numbers.allSatisfy({ $0 >= 0 }) else { return nil }
        return numbers
    }
}
