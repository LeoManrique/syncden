import Foundation
import SyncdenKit

/// The client calls that end in a native open: a file in Finder, a dashboard
/// page in the browser.
extension IPCClient {
    func openFileInExplorer(folderId: String, relativePath: String) async throws {
        let cfg = try await getConfig()
        guard let folder = cfg.folders.first(where: { $0.id == folderId }) else { return }
        let folderURL = URL(fileURLWithPath: folder.path)
        Native.reveal(file: folderURL.appendingPathComponent(relativePath))
    }

    /// Opens a web dashboard page under the daemon's relay, or the managed relay
    /// when the daemon's status cannot be read. Throws only when the open fails
    /// (an unsafe or non-web URL, no browser).
    func openWebDashboard(_ page: DashboardPage) async throws {
        let relayURL = (try? await getRelayStatus().relay_url) ?? ""
        try await Native.openURL(Self.dashboardURL(relayURL: relayURL, path: page.path))
    }
}
