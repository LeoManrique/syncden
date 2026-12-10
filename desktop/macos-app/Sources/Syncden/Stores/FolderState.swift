import SwiftUI
import SyncdenKit

/// How a folder's mark looks on the Mac: its icon and colours. The mark
/// itself, its words and its judge are the kit's.
extension FolderMark {
    var icon: IconName {
        switch self {
        case .upToDate: return .check
        case .syncing: return .sync
        case .waiting: return .history
        case .failed, .tooLarge, .missing, .unavailable: return .alert
        case .paused: return .pause
        case .stopped: return .forbid
        case .offline, .connecting, .disconnected: return .cloud
        case .limited: return .info
        }
    }

    /// The mark's colour.
    var color: KeyPath<Tokens, Color> {
        switch self {
        case .upToDate: return \.statusSuccess
        case .syncing: return \.accentPrimary
        case .waiting, .tooLarge, .paused, .limited: return \.statusWarning
        case .failed, .missing, .unavailable: return \.statusError
        case .stopped, .offline, .connecting, .disconnected: return \.textMuted
        }
    }

    /// The words' colour: a state that wants a look reads in the mark's
    /// colour, a healthy or greyed-out one stays muted.
    var wordsColor: KeyPath<Tokens, Color> {
        switch self {
        case .upToDate, .stopped, .offline, .connecting, .disconnected: return \.textMuted
        case .syncing, .waiting, .failed, .tooLarge, .paused, .missing, .unavailable, .limited: return color
        }
    }
}

extension AppModel {
    /// A folder's state from the stores the judge reads.
    func folderMark(_ folderId: String) -> FolderMark {
        FolderMark.judge(
            watch: watchStatus.watch(for: folderId),
            connection: relay.status?.status,
            rows: queue.rows(of: folderId)
        )
    }
}
