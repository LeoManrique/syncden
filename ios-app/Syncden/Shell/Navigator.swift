import Observation
import SwiftUI
import SyncdenKit

/// The shell's tabs, in the tab bar's order.
enum AppTab: Hashable {
    case home
    case files
    case activity
    case account
}

/// A page pushed on a tab's stack.
enum Route: Hashable {
    case folder(String)
    case folderOptions(String)
    case folderRules(String)
    case addFolder
    case syncDetails
    case devices
    case settings
    /// The skip list every folder shares.
    case globalRules

    /// The folder the page belongs to, if any.
    var folderId: String? {
        switch self {
        case let .folder(id), let .folderOptions(id), let .folderRules(id): id
        case .addFolder, .syncDetails, .devices, .settings, .globalRules: nil
        }
    }
}

/// Where the shell is: the tab in front, each tab's stack of pushed pages,
/// the issue picked for Home's card, and the file picked on the Files tab.
@Observable
final class Navigator {
    private(set) var tab: AppTab = .home
    private var paths: [AppTab: [Route]] = [:]
    /// The issue Home's card shows, by `Issue.id`, when the user picked one
    /// from its "Also" line or a notice's Show; nil means the most urgent.
    var focusedIssue: String?
    /// The file whose details the Files tab shows.
    var pickedFile: FileRef?

    /// The tab bar's selection: picking the tab already in front pops it to
    /// its root.
    var selection: Binding<AppTab> {
        Binding(get: { self.tab }, set: { self.select($0) })
    }

    /// A tab's stack, for its `NavigationStack`.
    func path(_ tab: AppTab) -> Binding<[Route]> {
        Binding(get: { self.paths[tab] ?? [] }, set: { self.paths[tab] = $0 })
    }

    func select(_ next: AppTab) {
        if next == tab { paths[next] = [] }
        tab = next
        focusedIssue = nil
    }

    /// `tab` in front at its root, as a way to it from another page opens
    /// it.
    func open(_ next: AppTab) {
        paths[next] = []
        tab = next
    }

    /// Whether some tab's stack still holds `route`: a page that disappears
    /// while it does was only hidden by another tab, not left.
    func holds(_ route: Route) -> Bool {
        paths.values.contains { $0.contains(route) }
    }

    /// Pushes `route` on the tab in front, never twice over itself.
    func push(_ route: Route) {
        var path = paths[tab] ?? []
        guard path.last != route else { return }
        path.append(route)
        paths[tab] = path
    }

    /// The Files tab at its root with `file` picked: Show in Files on a
    /// change, Show file in Sync details.
    func showFile(_ file: FileRef) {
        open(.files)
        pickedFile = file
    }

    /// Home's root, with `issue` on its card.
    func showIssue(_ issue: String) {
        paths[.home] = []
        tab = .home
        focusedIssue = issue
    }

    /// Pops every stack from the first page of a folder no longer configured,
    /// and drops a picked file of it. `keeping` is a folder being picked again,
    /// briefly gone while it is removed and added back.
    func forgetFolders(except configured: Set<String>, keeping: String?) {
        for (tab, path) in paths {
            if let gone = path.firstIndex(where: { route in
                route.folderId.map { $0 != keeping && !configured.contains($0) } ?? false
            }) {
                paths[tab] = Array(path[..<gone])
            }
        }
        if let file = pickedFile, file.folderId != keeping, !configured.contains(file.folderId) {
            pickedFile = nil
        }
    }

    /// Back to Home with no page pushed anywhere.
    func reset() {
        paths = [:]
        tab = .home
        focusedIssue = nil
        pickedFile = nil
    }
}
