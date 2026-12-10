import SwiftUI
import SyncdenKit

/// A domain status's presentation: a `ContractCopy` label, an icon, and colours
/// as token key paths resolved against the active `Tokens`.
struct StatusStyle {
    let label: String
    let color: KeyPath<Tokens, Color>
    let bgColor: KeyPath<Tokens, Color>
    let icon: IconName
}

/// The Files pill's mapping: label and colours only, no glyph.
struct FileStatusStyle {
    let label: String
    let color: KeyPath<Tokens, Color>
    let bgColor: KeyPath<Tokens, Color>
}

enum StatusStyles {
    /// Activity feed (past-tense labels). Exhaustive over the contract's
    /// `FileEventType`, so a new daemon type is a compile error here rather
    /// than a grey "Event" pill.
    static func activity(_ eventType: FileEventType) -> StatusStyle {
        switch eventType {
        case .created: return StatusStyle(label: ContractCopy.activityCreated, color: \.statusSuccess, bgColor: \.statusSuccessBg, icon: .created)
        case .modified: return StatusStyle(label: ContractCopy.activityModified, color: \.statusWarning, bgColor: \.statusWarningBg, icon: .modified)
        case .deleted: return StatusStyle(label: ContractCopy.activityDeleted, color: \.statusError, bgColor: \.statusErrorBg, icon: .deleted)
        case .renamed: return StatusStyle(label: ContractCopy.activityRenamed, color: \.statusInfo, bgColor: \.statusInfoBg, icon: .renamed)
        }
    }

    /// Sync details (imperative-verb labels). Exhaustive, as above.
    static func queue(_ eventType: FileEventType) -> StatusStyle {
        switch eventType {
        case .created: return StatusStyle(label: ContractCopy.queueVerbCreated, color: \.statusSuccess, bgColor: \.statusSuccessBg, icon: .created)
        case .modified: return StatusStyle(label: ContractCopy.queueVerbModified, color: \.statusWarning, bgColor: \.statusWarningBg, icon: .modified)
        case .deleted: return StatusStyle(label: ContractCopy.queueVerbDeleted, color: \.statusError, bgColor: \.statusErrorBg, icon: .deleted)
        case .renamed: return StatusStyle(label: ContractCopy.queueVerbRenamed, color: \.statusInfo, bgColor: \.statusInfoBg, icon: .renamed)
        }
    }

    /// The Sync details page's download row style. It has no verb, so one fixed
    /// style stands where `queue(_:)` does for an upload row.
    static let download = StatusStyle(label: ContractCopy.queueDownload, color: \.statusPurple, bgColor: \.statusPurpleBg, icon: .download)

    /// File sync status (the Files rows and their inspector): the shared
    /// words (`FileStatusCopy`) in this client's colours. Exhaustive over the
    /// contract's `FileStatus`, so a new core status is a compile error here.
    static func file(_ status: FileStatus) -> FileStatusStyle {
        let label = FileStatusCopy.label(status)
        switch status {
        case .synced: return FileStatusStyle(label: label, color: \.statusSuccess, bgColor: \.statusSuccessBg)
        case .pending, .pendingDelete: return FileStatusStyle(label: label, color: \.statusWarning, bgColor: \.statusWarningBg)
        case .uploading: return FileStatusStyle(label: label, color: \.statusInfo, bgColor: \.statusInfoBg)
        case .downloading: return FileStatusStyle(label: label, color: \.statusPurple, bgColor: \.statusPurpleBg)
        case .errorUpload, .errorDownload, .errorSave: return FileStatusStyle(label: label, color: \.statusError, bgColor: \.statusErrorBg)
        case .ignored: return FileStatusStyle(label: label, color: \.textMuted, bgColor: \.surfaceBorder)
        }
    }

    /// A file's status as its Files row and inspector show it: a parked
    /// too-large upload reads "Too large" in the warning colours, since it
    /// waits for a larger plan rather than failing; every other row reads its
    /// status.
    static func file(_ status: FileStatus, reason: FailReason?) -> FileStatusStyle {
        isTooLarge(status: status, reason: reason)
            ? FileStatusStyle(label: FileStatusCopy.label(status, reason: reason), color: \.statusWarning, bgColor: \.statusWarningBg)
            : file(status)
    }
}

extension StatusTone {
    /// The tone's mark and words: the status line's dot or spinner, the
    /// status card's glyph and border.
    var color: KeyPath<Tokens, Color> {
        switch self {
        case .error: return \.statusError
        case .warning: return \.statusWarning
        case .busy: return \.accentPrimary
        case .fine: return \.statusSuccess
        case .quiet: return \.textMuted
        }
    }

    /// The status card's glyph disc behind the mark.
    var background: KeyPath<Tokens, Color> {
        switch self {
        case .error: return \.statusErrorBg
        case .warning: return \.statusWarningBg
        case .busy: return \.accentSubtle
        case .fine: return \.statusSuccessBg
        case .quiet: return \.surfaceHover
        }
    }
}
