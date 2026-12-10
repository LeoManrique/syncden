/// The shared icon catalog's names. Raw values are the catalog's kebab-case
/// names. Both Apple apps draw them as SF Symbols.
public enum IconName: String, Sendable {
    case sync, settings, activity, cloud, google
    case plus, trash, play, pause, check, x, refresh
    case info, help, logout, server, folder
    case folderOpen = "folder-open"
    case folderClosed = "folder-closed"
    case file
    case chevronRight = "chevron-right"
    case chevronLeft = "chevron-left"
    case device, alert
    case configFile = "config-file"
    case forbid, created, modified, deleted, renamed, failed
    case download, card
    case home, account
    case more, history, phone, external, search

    /// The SF Symbol that draws it. Exhaustive over the catalog, so adding
    /// a name is adding its glyph. `google` is the one multi-colour icon;
    /// an app that draws Google's own mark never reaches this for it.
    public var systemName: String {
        switch self {
        case .sync, .refresh: "arrow.triangle.2.circlepath"
        case .settings: "gearshape"
        case .activity: "waveform.path.ecg"
        case .cloud: "cloud"
        case .google: "g.circle"
        case .server: "server.rack"
        case .device: "desktopcomputer"
        case .forbid: "nosign"
        case .card: "creditcard"
        case .plus, .created: "plus"
        case .modified: "pencil"
        case .trash, .deleted: "trash"
        case .play: "play.fill"
        case .pause: "pause.fill"
        case .check: "checkmark"
        case .x: "xmark"
        case .info: "info.circle"
        case .help: "questionmark.circle"
        case .logout: "rectangle.portrait.and.arrow.right"
        case .folder, .folderClosed: "folder.fill"
        case .folderOpen: "folder"
        case .file: "doc.fill"
        case .chevronRight: "chevron.right"
        case .chevronLeft: "chevron.left"
        case .alert: "exclamationmark.circle"
        case .configFile: "doc.text"
        case .renamed: "arrow.right"
        case .download: "arrow.down.to.line"
        case .failed: "xmark.circle"
        case .home: "house"
        case .account: "person.crop.circle.fill"
        case .more: "ellipsis"
        case .history: "clock"
        case .phone: "iphone"
        case .external: "arrow.up.forward.square"
        case .search: "magnifyingglass"
        }
    }
}
