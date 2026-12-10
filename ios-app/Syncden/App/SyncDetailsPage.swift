import SwiftUI
import SyncdenKit

/// Sync details: the transfers the core keeps retrying, then the uploads too
/// large for the plan, then those moving or waiting, both directions together.
struct SyncDetailsPage: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let entries = model.queue.entries
        let failed = entries.filter { $0.bucket == .retrying }
        let tooLarge = entries.filter { $0.bucket == .tooLarge }
        let active = entries.filter { $0.bucket != .retrying && $0.bucket != .tooLarge }
        let relayStatus = model.relay.status?.status
        List {
            Section {
                Text(model.queue.summary).foregroundStyle(.secondary)
            }
            if !failed.isEmpty {
                Section {
                    ForEach(failed) { StuckRow(entry: $0, tooLarge: false) }
                } header: {
                    Text(ContractCopy.syncDetailsFailedTitle)
                } footer: {
                    Text(ContractCopy.syncDetailsFailedSubtitle)
                }
            }
            if !tooLarge.isEmpty {
                Section {
                    ForEach(tooLarge) { StuckRow(entry: $0, tooLarge: true) }
                } header: {
                    Text(ContractCopy.syncDetailsTooLargeTitle)
                } footer: {
                    Text(ContractCopy.syncDetailsTooLargeSubtitle)
                }
            }
            if !active.isEmpty {
                Section {
                    ForEach(active) { TransferRow(entry: $0) }
                } header: {
                    Text(QueueCopy.activeTitle(relayStatus: relayStatus))
                } footer: {
                    if let subtitle = QueueCopy.activeSubtitle(relayStatus: relayStatus) { Text(subtitle) }
                }
            }
            if entries.isEmpty {
                ContentUnavailableView(
                    ContractCopy.queueEmpty,
                    systemImage: IconName.check.systemName,
                    description: Text(ContractCopy.syncDetailsEmptyBody)
                )
            }
        }
        .navigationTitle(ContractCopy.shellPageSyncDetails)
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// A transfer moving or waiting: its way's glyph, its name, which way and
/// where, and its status.
private struct TransferRow: View {
    @Environment(AppModel.self) private var model
    let entry: QueueEntry

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: icon.systemName)
                .foregroundStyle(download ? .purple : .secondary)
                .frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(basename(entry.path)).lineLimit(1).truncationMode(.middle)
                Text(QueueCopy.transferDetail(entry, config: model.config))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            Spacer(minLength: 8)
            Text(QueueCopy.pillLabel(entry.status))
                .font(.caption.weight(.medium))
                .foregroundStyle(pillColor)
        }
    }

    private var download: Bool {
        if case .download = entry.direction { return true }
        return false
    }

    private var icon: IconName {
        switch entry.direction {
        case let .upload(kind): ChangeStyle.icon(kind)
        case .download: .download
        }
    }

    /// An upload moving in the accent, a download in purple, a row in error
    /// as a warning; the rest muted.
    private var pillColor: Color {
        switch entry.status {
        case .uploading: .accentColor
        case .downloading: .purple
        case .errorUpload, .errorDownload: .orange
        case .pending, .pendingDelete, .synced, .errorSave, .ignored: .secondary
        }
    }
}

/// A transfer that does not move on its own: one the core keeps retrying,
/// or an upload too large for the plan. What it is, where, which way and
/// why, and the way to the file on the Files tab while its folder is
/// configured.
private struct StuckRow: View {
    @Environment(AppModel.self) private var model
    let entry: QueueEntry
    let tooLarge: Bool

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: (tooLarge ? IconName.alert : .failed).systemName)
                .foregroundStyle(tooLarge ? .orange : .red)
                .frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(basename(entry.path)).lineLimit(1).truncationMode(.middle)
                Text(QueueCopy.stuckDetail(entry, config: model.config, limit: model.relay.maxFileSize))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
            Spacer(minLength: 8)
            if model.config.folders.contains(where: { $0.id == entry.folderId }) {
                Button(ContractCopy.syncDetailsShowFile) {
                    model.nav.showFile(FileRef(folderId: entry.folderId, path: entry.path))
                }
                .font(.footnote.weight(.semibold))
                .buttonStyle(.borderless)
            }
        }
    }
}
