import SwiftUI
import SyncdenKit

/// How far a directory level steps in.
private let indentStep: CGFloat = 14

/// The colour of a file's status. A parked too-large upload waits for a
/// larger plan rather than failing, so it reads as a warning.
enum FileStatusStyle {
    static func color(_ status: FileStatus, reason: FailReason?) -> Color {
        if isTooLarge(status: status, reason: reason) { return .orange }
        switch status {
        case .synced: return .green
        case .pending, .pendingDelete: return .orange
        case .uploading: return .accentColor
        case .downloading: return .purple
        case .errorUpload, .errorDownload, .errorSave: return .red
        case .ignored: return .secondary
        }
    }
}

/// A file's status: a quiet tick when synced, its words in a pill
/// otherwise.
struct FileStatusMark: View {
    let file: TrackedFile

    var body: some View {
        if file.status == .synced {
            Image(systemName: IconName.check.systemName)
                .font(.footnote.weight(.bold))
                .foregroundStyle(.green)
                .accessibilityLabel(ContractCopy.fileStatusSynced)
        } else {
            let color = FileStatusStyle.color(file.status, reason: file.fail_reason)
            Text(FileStatusCopy.label(file.status, reason: file.fail_reason))
                .font(.caption.weight(.medium))
                .foregroundStyle(color)
                .padding(.horizontal, 8)
                .padding(.vertical, 2)
                .background(color.opacity(0.15), in: Capsule())
        }
    }
}

/// A folder's group header: its chevron, its glyph, its name over "No files
/// yet" for an empty group and its pending and error counts, and the way to
/// the folder's page. A tap elsewhere on it folds or unfolds the group.
struct GroupHeader: View {
    @Environment(AppModel.self) private var model
    let group: TreeNode<TrackedFile>
    let index: FileIndex
    let tree: FileTreeState

    var body: some View {
        let open = tree.expanded.contains(group.id)
        let pending = index.count(.pending, in: group.syncFolder)
        let errors = index.count(.errors, in: group.syncFolder)
        HStack(spacing: 8) {
            Button {
                withAnimation(.snappy(duration: 0.2)) { tree.toggle(group.id) }
            } label: {
                HStack(spacing: 10) {
                    Chevron(open: open).opacity(group.children.isEmpty ? 0 : 1)
                    Image(systemName: (open ? IconName.folderOpen : .folderClosed).systemName)
                        .foregroundStyle(.orange)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(model.config.name(of: group.syncFolder))
                            .fontWeight(.medium)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        if group.children.isEmpty {
                            Text(ContractCopy.foldersNoFiles).font(.footnote).foregroundStyle(.secondary)
                        }
                        if pending > 0 || errors > 0 {
                            HStack(spacing: 6) {
                                if pending > 0 {
                                    CountPill(text: fillCopy(ContractCopy.filesGroupPending, ["count": "\(pending)"]),
                                              color: .orange)
                                }
                                if errors > 0 {
                                    CountPill(text: fillCopy(ContractCopy.filesGroupErrors, ["count": "\(errors)"]),
                                              color: .red)
                                }
                            }
                        }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(group.children.isEmpty ? "" : open ? PhoneCopy.expanded : PhoneCopy.collapsed)
            Button(ContractCopy.filesFolderDetails) { model.nav.push(.folder(group.syncFolder)) }
                .font(.footnote)
                .buttonStyle(.borderless)
        }
    }
}

/// A directory in a group: a tap opens or closes it.
struct DirectoryRow: View {
    let node: TreeNode<TrackedFile>
    let depth: Int
    let tree: FileTreeState

    var body: some View {
        let open = tree.expanded.contains(node.id)
        Button {
            withAnimation(.snappy(duration: 0.2)) { tree.toggle(node.id) }
        } label: {
            HStack(spacing: 8) {
                Chevron(open: open).opacity(node.children.isEmpty ? 0 : 1)
                Image(systemName: (open ? IconName.folderOpen : .folderClosed).systemName)
                    .foregroundStyle(.orange)
                Text(node.name).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 0)
            }
            .padding(.leading, CGFloat(depth) * indentStep)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityValue(node.children.isEmpty ? "" : open ? PhoneCopy.expanded : PhoneCopy.collapsed)
    }
}

/// A file in a group: its name over its size and when it last changed, and
/// its status. A tap opens its details.
struct FileRow: View {
    @Environment(AppModel.self) private var model
    let file: TrackedFile
    let depth: Int

    var body: some View {
        let changed = formatTimeAgo(file.last_modified, now: model.tick.now).label
        PickableFile(file: file) {
            HStack(spacing: 8) {
                // The chevron's room, so names line up with directories'.
                Chevron(open: false).hidden()
                Image(systemName: IconName.file.systemName).foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(basename(file.relative_path)).lineLimit(1).truncationMode(.middle)
                    Text([formatSize(file.file_size), changed].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                FileStatusMark(file: file)
            }
            .padding(.leading, CGFloat(depth) * indentStep)
        }
    }
}

/// A file a search or a filter found: its name over its folder and
/// directory, and its status. A tap opens its details.
struct MatchRow: View {
    @Environment(AppModel.self) private var model
    let file: TrackedFile

    var body: some View {
        PickableFile(file: file) {
            HStack(spacing: 10) {
                Image(systemName: IconName.file.systemName).foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(basename(file.relative_path)).lineLimit(1).truncationMode(.middle)
                    Text(folderLocation(folder: model.config.name(of: file.sync_folder),
                                        directory: dirname(file.relative_path)))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer(minLength: 8)
                FileStatusMark(file: file)
            }
        }
    }
}

/// A file's row as a button that picks it, highlighted while it is the
/// picked one.
private struct PickableFile<Label: View>: View {
    @Environment(AppModel.self) private var model
    let file: TrackedFile
    @ViewBuilder let label: () -> Label

    var body: some View {
        let ref = FileRef(file)
        Button { model.nav.pickedFile = ref } label: {
            label().contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowBackground(model.nav.pickedFile == ref ? Color.accentColor.opacity(0.15) : nil)
    }
}

/// A count in its colour, on a tint of it.
private struct CountPill: View {
    let text: String
    let color: Color

    var body: some View {
        Text(text)
            .font(.caption.weight(.medium))
            .foregroundStyle(color)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .background(color.opacity(0.15), in: Capsule())
    }
}

/// A fold's chevron: right while closed, down while open.
private struct Chevron: View {
    let open: Bool

    var body: some View {
        Image(systemName: IconName.chevronRight.systemName)
            .font(.footnote.weight(.semibold))
            .foregroundStyle(.tertiary)
            .rotationEffect(.degrees(open ? 90 : 0))
            .frame(width: 12)
    }
}
