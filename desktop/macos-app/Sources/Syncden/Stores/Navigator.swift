import Observation
import SyncdenKit

/// The pages of the main shell. Home, Files and Activity
/// are the sidebar's places; Account is the account row and Settings the gear
/// (⌘,). Sync details and a folder's page are pushed over another page.
enum Page: Hashable {
    case home, files, activity, account, settings
    case syncDetails
    /// A folder's page, by the folder's id.
    case folder(String)

    /// The page's name. A folder's page goes by its folder's name, which only
    /// the config knows, so it says the id here.
    var title: String {
        switch self {
        case .home: return ContractCopy.shellPageHome
        case .files: return ContractCopy.shellPageFiles
        case .activity: return ContractCopy.shellPageActivity
        case .account: return ContractCopy.shellPageAccount
        case .settings: return ContractCopy.shellPageSettings
        case .syncDetails: return ContractCopy.shellPageSyncDetails
        case let .folder(id): return id
        }
    }

    var icon: IconName {
        switch self {
        case .home: return .home
        case .files: return .file
        case .activity: return .activity
        case .account: return .account
        case .settings: return .settings
        case .syncDetails: return .sync
        case .folder: return .folder
        }
    }

    /// A page only ever opened over another, never a sidebar place.
    var isPushed: Bool {
        switch self {
        case .syncDetails, .folder: return true
        case .home, .files, .activity, .account, .settings: return false
        }
    }
}

/// A folder page's tabs.
enum FolderTab: CaseIterable, Hashable {
    case files, changes, options

    var title: String {
        switch self {
        case .files: return ContractCopy.folderPageTabFiles
        case .changes: return ContractCopy.folderPageTabChanges
        case .options: return ContractCopy.folderPageTabOptions
        }
    }
}

/// A modal over the shell: Add folder, with the id of a
/// folder another device syncs when it joins one.
enum Sheet: Equatable {
    case addFolder(joining: String?)
}

/// The sheet on screen and its serial number: each presentation is a new
/// one, so a request started by a sheet the user closed can tell it is gone
/// even when the same kind of sheet is open again.
struct PresentedSheet: Equatable, Identifiable {
    let id: Int
    let sheet: Sheet
}

/// Where the user is in the main shell. One per app, owned by `AppModel` so
/// the menu commands reach it too. Changing page issues no daemon call.
@MainActor @Observable
final class Navigator {
    /// The pages above Home, the last one showing; empty means Home.
    private(set) var stack: [Page] = []
    /// The issue Home's status card shows, by `Issue.id`, when the user
    /// picked one from its "Also" line; nil means the most urgent.
    var focusedIssue: String?
    /// The sheet over the shell, if any.
    private(set) var sheet: PresentedSheet?
    /// The open folder page's tab. Set by every opening, so a page always
    /// starts on the tab it was opened for.
    var folderTab: FolderTab = .files
    /// The file picked in the browser on screen: the Files page's, or the
    /// open folder page's Files tab's.
    var selectedFile: FileRef?
    @ObservationIgnored private var sheetSerial = 0

    var page: Page { stack.last ?? .home }

    /// The sidebar place the current page belongs to: Home under a page
    /// pushed over it.
    var section: Page {
        guard let first = stack.first, !first.isPushed else { return .home }
        return first
    }

    /// The page under the current one, for the back link.
    var parent: Page {
        stack.count >= 2 ? stack[stack.count - 2] : .home
    }

    /// Jumps to a top-level place. A picked issue or file does not outlive
    /// the visit, and no sheet stays over a page it was not opened on, so
    /// sign-out and leaving Home drop them all.
    func go(_ page: Page) {
        stack = page == .home ? [] : [page]
        focusedIssue = nil
        selectedFile = nil
        sheet = nil
    }

    /// Opens `page` over the current one.
    func push(_ page: Page) {
        stack.append(page)
    }

    /// Opens a folder's page on `tab`, with nothing picked in its Files tab:
    /// over the current page, or in place when that is the folder's page
    /// already.
    func openFolder(_ id: String, tab: FolderTab = .files) {
        folderTab = tab
        selectedFile = nil
        if page != .folder(id) { push(.folder(id)) }
    }

    /// "Show in Files" and "Show file": `file` picked in the browser of the
    /// scope the link comes from. On its folder's page, the folder's Files
    /// tab; anywhere else (Activity, Sync details), the Files page.
    func showFile(_ file: FileRef) {
        if page == .folder(file.folderId) {
            folderTab = .files
            selectedFile = file
        } else {
            go(.files)
            selectedFile = file
        }
    }

    /// The back link.
    func pop() {
        if !stack.isEmpty { stack.removeLast() }
    }

    /// Drops every page of a folder the config no longer lists, and a file
    /// picked in one.
    func forgetFolders(except ids: Set<String>) {
        let kept = stack.filter { page in
            if case let .folder(id) = page { return ids.contains(id) }
            return true
        }
        if kept != stack { stack = kept }
        if let file = selectedFile, !ids.contains(file.folderId) { selectedFile = nil }
    }

    /// The gear and ⌘,: Settings, or back to Home from Settings.
    func toggleSettings() {
        go(section == .settings ? .home : .settings)
    }

    /// Opens `sheet` over the shell, in place of any other.
    func present(_ sheet: Sheet) {
        sheetSerial += 1
        self.sheet = PresentedSheet(id: sheetSerial, sheet: sheet)
    }

    func dismissSheet() {
        sheet = nil
    }
}
