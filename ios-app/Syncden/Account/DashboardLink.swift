import SwiftUI
import SyncdenKit

extension AppModel {
    /// A web dashboard page under the relay the core is pinned to, or the
    /// managed relay before its status was read.
    func dashboardPage(_ page: DashboardPage) -> URL? {
        URL(string: IPCClient.dashboardURL(relayURL: relay.status?.relay_url ?? "", path: page.path))
    }
}

extension OpenURLAction {
    /// Opens a dashboard page in the browser; `failed` gets the words for a
    /// page that did not open.
    func dashboard(_ url: URL?, failed: @escaping (String) -> Void) {
        let reason = PhoneCopy.couldNot(PhoneCopy.openDashboard, PhoneCopy.linkNotOpened)
        guard let url else {
            failed(reason)
            return
        }
        self(url) { accepted in
            if !accepted { failed(reason) }
        }
    }
}
