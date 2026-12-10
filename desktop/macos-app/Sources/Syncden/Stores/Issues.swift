import Foundation
import SyncdenKit

/// The app's status as the kit's `StatusBoard` judges it, for the desktop:
/// the version mismatch its spawned daemon can show, and the picked issue
/// the navigator keeps.
extension AppModel {
    var status: StatusBoard {
        StatusBoard(
            host: .desktop, config: config, relay: relay, queue: queue, watchStatus: watchStatus,
            billing: billing, summary: summary, versionMismatch: versionMismatch
        )
    }

    /// Every current issue, most urgent first.
    var issues: [Issue] { status.issues }

    var statusLine: StatusLine { status.statusLine }

    /// An issue's few words, its folders by name.
    func short(_ issue: Issue) -> String { status.short(issue) }

    /// The issue Home's card shows: the one the user picked from the "Also"
    /// line while it lasts, else the most urgent.
    var focusedIssue: Issue? { status.focused(picked: nav.focusedIssue) }

    /// The card for an issue, or for the calm state when there is none.
    func statusCard(_ issue: Issue?) -> StatusCardContent { status.card(issue) }
}
