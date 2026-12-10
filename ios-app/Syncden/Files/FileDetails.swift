import SwiftUI
import SyncdenKit

/// The picked file's details sheet: where it sits, its status, why it is
/// not synced, this device's copy, what this device last sent or received
/// of it, and Delete on every device once the file has a relay-side record.
/// A file the rows no longer hold reads "File not found".
struct FileDetails: View {
    @Environment(AppModel.self) private var model
    let ref: FileRef
    @State private var confirmingDelete = false

    var body: some View {
        NavigationStack {
            Group {
                if !model.files.loaded {
                    ProgressView()
                } else if let file = model.files.index.file(ref) {
                    content(file)
                } else {
                    ContentUnavailableView(
                        ContractCopy.filesNotFoundTitle,
                        systemImage: IconName.file.systemName,
                        description: Text(ContractCopy.filesNotFoundBody)
                    )
                }
            }
            .navigationTitle(ContractCopy.filesDetails)
            .navigationBarTitleDisplayMode(.inline)
        }
        // The delete's question counts the folder's devices.
        .onAppear { model.devices.watch() }
        .onDisappear {
            model.devices.unwatch()
            model.files.dismissDeleteError(ref)
        }
    }

    private func content(_ file: TrackedFile) -> some View {
        let remote = model.files.remote[ref]
        let onRelay = remote.map { !$0.remote_hash.isEmpty } ?? false
        return List {
            Section {
                HStack(spacing: 12) {
                    Image(systemName: IconName.file.systemName)
                        .font(.title2)
                        .foregroundStyle(.secondary)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(basename(ref.path)).font(.headline).textSelection(.enabled)
                        Text(folderLocation(folder: model.config.name(of: ref.folderId), directory: dirname(ref.path)))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
                HStack(spacing: 8) {
                    FileStatusMark(file: file)
                    // The core reports a status per transfer, not bytes
                    // moved, so a moving file gets a spinner, no percentage.
                    if file.status == .uploading || file.status == .downloading {
                        ProgressView().controlSize(.small)
                    }
                }
            }
            if FileFilter.errors.matches(file.status) {
                failure(file)
            }
            Section(ContractCopy.filesOnThisDevice) {
                LabeledContent(ContractCopy.filesSize, value: formatSize(file.file_size))
                LabeledContent(ContractCopy.filesModified, value: formatDateTime(file.last_modified))
            }
            Section(ContractCopy.filesOnTheRelay) {
                if let remote, onRelay {
                    LabeledContent(ContractCopy.filesContentHash) {
                        Text(String(remote.remote_hash.prefix(8))).monospaced().textSelection(.enabled)
                    }
                    let synced = formatTimeAgo(remote.synced_at, now: model.tick.now).label
                    if !synced.isEmpty {
                        LabeledContent(ContractCopy.filesLastSynced, value: synced)
                    }
                } else {
                    Text(ContractCopy.filesNotOnRelay).foregroundStyle(.secondary)
                }
            }
            if let remote, onRelay {
                deleteSection(file, remote: remote)
            }
        }
    }

    /// Why the file isn't synced: its reason when the core recorded one,
    /// with the raw error under it for a closer look. A too-large file waits
    /// rather than fails, so it reads as a warning.
    private func failure(_ file: TrackedFile) -> some View {
        let tooLarge = isTooLarge(status: file.status, reason: file.fail_reason)
        let title = file.fail_reason.map { FailReasonCopy.label($0, limit: model.relay.maxFileSize) }
            ?? ContractCopy.filesFailedTitle
        return Section {
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.subheadline.weight(.medium)).foregroundStyle(tooLarge ? .orange : .red)
                Text(tooLarge ? ContractCopy.filesTooLargeBody : ContractCopy.filesFailedBody).font(.footnote)
                if file.fail_reason != nil, let detail = file.fail_detail, !detail.isEmpty {
                    Text(detail)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            .listRowBackground((tooLarge ? Color.orange : .red).opacity(0.12))
        }
    }

    /// Delete on every device, asked first; off while a delete is pending or
    /// out. An accepted delete closes the sheet, and a refusal stays under the
    /// button until the next attempt.
    private func deleteSection(_ file: TrackedFile, remote: RemoteFileStateInfo) -> some View {
        let busy = model.files.isDeleting(ref) || remote.status == .pendingDelete || file.status == .pendingDelete
        return Section {
            Button(role: .destructive) {
                confirmingDelete = true
            } label: {
                Label(ContractCopy.filesDelete, systemImage: IconName.trash.systemName)
                    .frame(maxWidth: .infinity)
            }
            .disabled(busy)
            .confirmationDialog(
                deleteQuestion(basename(ref.path), devices: model.devices.deviceCount(ref.folderId)),
                isPresented: $confirmingDelete,
                titleVisibility: .visible
            ) {
                Button(ContractCopy.folderPageConfirm, role: .destructive) { delete() }
                Button(ContractCopy.folderPageCancel, role: .cancel) { model.files.dismissDeleteError(ref) }
            }
        } footer: {
            if let error = model.files.deleteErrors[ref] {
                Text(error).foregroundStyle(.red)
            }
        }
    }

    private func delete() {
        Task {
            if await model.files.delete(ref), model.nav.pickedFile == ref {
                model.nav.pickedFile = nil
            }
        }
    }
}
