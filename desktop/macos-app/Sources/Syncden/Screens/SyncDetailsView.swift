import SwiftUI
import SyncdenKit

/// Sync details, pushed over Home or a folder page: the transfers the daemon
/// keeps retrying, then the uploads too large for the plan, then the active
/// transfers in both directions. No retry and no byte progress: the daemon
/// retries on its own and reports a status per row.
struct SyncDetailsView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let entries = model.queue.entries
        let failed = entries.filter { $0.bucket == .retrying }
        let tooLarge = entries.filter { $0.bucket == .tooLarge }
        let active = entries.filter { $0.bucket != .retrying && $0.bucket != .tooLarge }
        VStack(alignment: .leading, spacing: Metrics.stackSpacing) {
            SectionHeader(icon: .sync, title: ContractCopy.shellPageSyncDetails, subtitle: model.queue.summary)
            if !failed.isEmpty {
                ListCard(icon: .alert, title: ContractCopy.syncDetailsFailedTitle,
                         subtitle: ContractCopy.syncDetailsFailedSubtitle) {
                    DividedRows(items: failed, id: \.id) { StuckRow(entry: $0, style: StuckRow.failedStyle) }
                }
            }
            if !tooLarge.isEmpty {
                ListCard(icon: .alert, title: ContractCopy.syncDetailsTooLargeTitle,
                         subtitle: ContractCopy.syncDetailsTooLargeSubtitle) {
                    DividedRows(items: tooLarge, id: \.id) { StuckRow(entry: $0, style: StuckRow.tooLargeStyle) }
                }
            }
            if !active.isEmpty {
                ListCard(icon: .sync, title: activeTitle, subtitle: activeSubtitle) {
                    DividedRows(items: active, id: \.id) { TransferRow(entry: $0) }
                }
            }
            if entries.isEmpty {
                CardSection {
                    EmptyState(icon: .check, title: ContractCopy.queueEmpty, description: ContractCopy.syncDetailsEmptyBody)
                }
            }
        }
    }

    private var activeTitle: String { QueueCopy.activeTitle(relayStatus: model.relay.status?.status) }

    private var activeSubtitle: String? { QueueCopy.activeSubtitle(relayStatus: model.relay.status?.status) }
}

/// A transfer moving or waiting: its name, which way and where, and its
/// status. No bar: the daemon reports a status per row, not bytes moved.
private struct TransferRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let entry: QueueEntry

    var body: some View {
        HStack(spacing: 12) {
            StatusLead(style: style)
            VStack(alignment: .leading, spacing: 2) {
                Text(basename(entry.path))
                    .font(.system(size: Metrics.fontBody))
                    .foregroundStyle(tokens.textPrimary)
                    .lineLimit(1).truncationMode(.middle)
                    .help(entry.path)
                Text(detail)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                    .lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 8)
            QueueStatusPill(status: entry.status)
        }
        .padding(.horizontal, 16).padding(.vertical, 9)
    }

    private var style: StatusStyle {
        switch entry.direction {
        case let .upload(kind): return StatusStyles.queue(kind)
        case .download: return StatusStyles.download
        }
    }

    private var detail: String { QueueCopy.transferDetail(entry, config: model.config) }
}

/// A transfer that does not move on its own: one the sync service keeps
/// retrying, or an upload too large for the plan. What it is, where, which
/// way, why, and the way to the file. There is no retry command to show.
private struct StuckRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let entry: QueueEntry
    let style: StatusStyle

    static let failedStyle = StatusStyle(
        label: ContractCopy.syncDetailsRetrying, color: \.statusError, bgColor: \.statusErrorBg, icon: .failed)

    /// A too-large file waits rather than fails, so it reads as a warning.
    static let tooLargeStyle = StatusStyle(
        label: ContractCopy.tooLarge, color: \.statusWarning, bgColor: \.statusWarningBg, icon: .alert)

    var body: some View {
        HStack(spacing: 12) {
            StatusLead(style: style).help(style.label)
            VStack(alignment: .leading, spacing: 2) {
                Text(basename(entry.path))
                    .font(.system(size: Metrics.fontBody))
                    .foregroundStyle(tokens.textPrimary)
                    .lineLimit(1).truncationMode(.middle)
                    .help(entry.path)
                Text(detail)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            if model.config.folders.contains(where: { $0.id == entry.folderId }) {
                Button(ContractCopy.syncDetailsShowFile) {
                    model.nav.showFile(FileRef(folderId: entry.folderId, path: entry.path))
                }
                .buttonStyle(GhostButtonStyle())
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 9)
    }

    private var detail: String {
        QueueCopy.stuckDetail(entry, config: model.config, limit: model.relay.maxFileSize)
    }
}

/// A queue row's status pill, exhaustive over `FileStatus`: failed uploads and
/// downloads read as retrying, and the statuses a queue row never carries
/// share the neutral pill. The text is `QueueCopy.pillLabel`'s.
private struct QueueStatusPill: View {
    let status: FileStatus

    var body: some View {
        let label = QueueCopy.pillLabel(status)
        switch status {
        case .uploading: TokenPill(text: label, color: \.accentPrimary, bg: \.accentSubtle, dot: true)
        case .downloading: TokenPill(text: label, color: \.statusPurple, bg: \.statusPurpleBg, dot: true)
        case .errorUpload, .errorDownload:
            TokenPill(text: label, color: \.statusWarning, bg: \.statusWarningBg, dot: true)
        case .pending, .pendingDelete, .synced, .errorSave, .ignored:
            TokenPill(text: label, color: \.textMuted, bg: \.surfaceBorder)
        }
    }
}
