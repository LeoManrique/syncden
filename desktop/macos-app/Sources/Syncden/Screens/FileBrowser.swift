import SwiftUI
import SyncdenKit

/// A file browser: the files of `scope` as a tree, with a search and the
/// Pending and Errors filters (either one flattens the tree into a list), and
/// the picked file's inspector beside it. A click picks a file, a double-click
/// shows it in Finder.
struct FileBrowser: View {
    @Environment(AppModel.self) private var model
    let scope: FileScope
    // Kept while the inspector covers the browser in a narrow window.
    @State private var tree = TreeState()
    @State private var query = ""
    @State private var filter: FileFilter = .all

    var body: some View {
        InspectorSplit(showsInspector: model.nav.selectedFile != nil) {
            FileBrowserCard(scope: scope, tree: tree, query: $query, filter: $filter)
        } inspector: {
            if let file = model.nav.selectedFile {
                InspectorCard(onClose: { model.nav.selectedFile = nil }) {
                    FileInspector(scope: scope, ref: file).id(file)
                }
            }
        }
        .task(id: scope) {
            await model.files.open(scope)
            seed()
        }
        .onChange(of: model.files.loaded) { _, _ in seed() }
        .onDisappear { model.files.close(scope) }
    }

    /// The tree's expansion, seeded once the first read lands. On the Files
    /// page every group opens, its directories closed but the picked file's;
    /// on a Files tab every directory opens for a small folder, only the
    /// picked file's for a big one.
    private func seed() {
        let files = model.files
        guard files.loaded, files.scope == scope, !tree.seeded else { return }
        let picked = model.nav.selectedFile?.directoryKeys ?? []
        switch scope {
        case .all:
            tree.seed(model.config.folders.map { treeKey(folder: $0.id, path: "") } + picked)
        case let .folder(id):
            let roots = files.index.trees[id]?.children ?? []
            tree.seed(files.files.count <= ContractPolicy.treeExpandAllLimit ? allFolderKeys(roots) : picked)
        }
    }
}

/// Where a file sits, as its list row and its inspector say it: the folder's
/// name, then the directory inside it, on the Files page; only the directory
/// on a folder's own page.
@MainActor private func fileLocation(_ file: FileRef, scope: FileScope, config: ConfigStore) -> String {
    switch scope {
    case .all: return folderLocation(folder: config.name(of: file.folderId), directory: dirname(file.path))
    case .folder: return inspectorLocation(of: file.path)
    }
}

// MARK: - Browser

/// The search, the filters and the files; the browser owns their state.
private struct FileBrowserCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let scope: FileScope
    let tree: TreeState
    @Binding var query: String
    @Binding var filter: FileFilter

    private var files: FilesStore { model.files }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            TokenDivider()
            content
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .card(tokens)
    }

    private var toolbar: some View {
        let search = SearchField(prompt: scope == .all ? ContractCopy.filesSearchAll : ContractCopy.filesSearch,
                                 text: $query)
            .frame(maxWidth: ContractLayout.fileSearchWidth)
        let chips = HStack(spacing: 6) {
            ForEach(FileFilter.allCases, id: \.self) { option in
                FilterChip(label: option.title, count: files.index.count(option), selected: filter == option) {
                    filter = option
                }
            }
        }
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) {
                search
                chips
                Spacer(minLength: 0)
            }
            VStack(alignment: .leading, spacing: 10) {
                search
                chips
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
    }

    private var needle: String {
        query.trimmingCharacters(in: .whitespaces).lowercased()
    }

    /// The Files page shows a group per folder even before any file
    /// arrives; a Files tab has no tree until its folder holds something.
    private var isEmpty: Bool {
        switch scope {
        case .all: return model.config.folders.isEmpty
        case .folder: return files.files.isEmpty
        }
    }

    @ViewBuilder
    private var content: some View {
        if !files.loaded {
            if files.error != nil {
                EmptyState(icon: .failed, title: ContractCopy.filesLoadFailed) {
                    Button(ContractCopy.filesRetry) { Task { await files.retry() } }
                        .buttonStyle(SecondaryButtonStyle())
                        .disabled(files.loading)
                }
            } else {
                VStack(spacing: 8) {
                    ForEach(0..<5, id: \.self) { i in
                        Skeleton(height: 20).padding(.leading, CGFloat(i % 3) * ContractLayout.treeIndentStep)
                    }
                }
                .padding(12)
            }
        } else if isEmpty {
            EmptyState(icon: .file, title: ContractCopy.filesEmptyTitle,
                       description: scope == .all ? nil : ContractCopy.filesEmptyBody)
        } else if filter == .all && needle.isEmpty {
            treeContent
        } else {
            listContent
        }
    }

    @ViewBuilder
    private var treeContent: some View {
        let index = files.index
        let roots: [TreeNode<TrackedFile>] = switch scope {
        case .all: index.groups(model.config.folders)
        // The folder's own root is the page, so the tree starts at its
        // children.
        case let .folder(id): index.trees[id]?.children ?? []
        }
        let keys = allFolderKeys(roots)
        TreeToolbar(
            onExpandAll: { tree.setExpanded(keys) },
            onCollapseAll: { tree.setExpanded([]) },
            countLabel: fileCount(index.leaves.count),
            disabled: keys.isEmpty
        )
        TokenDivider()
        ScrollView {
            switch scope {
            case .all:
                TreeView(roots: roots, state: tree, onActivate: select) { group in
                    GroupTrailing(group: group, index: index)
                } fileRow: { file, indent in
                    treeRow(file, indent: indent)
                }
                .padding(.vertical, 6)
            case .folder:
                TreeView(roots: roots, state: tree, onActivate: select) { file, indent in
                    treeRow(file, indent: indent)
                }
                .padding(.vertical, 6)
            }
        }
    }

    private func treeRow(_ file: TrackedFile, indent: CGFloat) -> some View {
        FileTreeRow(file: file, indent: indent, selected: model.nav.selectedFile == FileRef(file), onSelect: select)
    }

    @ViewBuilder
    private var listContent: some View {
        let matches = files.index.leaves.filter {
            filter.matches($0.status) && (needle.isEmpty || $0.relative_path.lowercased().contains(needle))
        }
        if matches.isEmpty {
            // The filter's own words only while no search narrows it.
            EmptyState(title: needle.isEmpty && filter == .errors ? noErrors : ContractCopy.filesNoMatch,
                       description: needle.isEmpty && filter == .pending ? ContractCopy.filesNoPending : nil)
        } else {
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(Array(matches.enumerated()), id: \.element.id) { index, file in
                        if index > 0 { TokenDivider() }
                        FileListRow(file: file, location: fileLocation(FileRef(file), scope: scope, config: model.config),
                                    selected: model.nav.selectedFile == FileRef(file), onSelect: select)
                    }
                }
            }
        }
    }

    private var noErrors: String {
        scope == .all ? ContractCopy.filesNoErrorsAll : ContractCopy.filesNoErrors
    }

    private func select(_ file: TrackedFile) {
        model.nav.selectedFile = FileRef(file)
    }
}

/// The end of a folder's group row on the Files page: "No files yet" for a
/// folder with none, its Pending and Errors counts when they are not zero,
/// and the way to the folder's page.
private struct GroupTrailing: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let group: TreeNode<TrackedFile>
    let index: FileIndex

    var body: some View {
        let pending = index.count(.pending, in: group.syncFolder)
        let errors = index.count(.errors, in: group.syncFolder)
        HStack(spacing: 8) {
            if group.children.isEmpty {
                Text(ContractCopy.foldersNoFiles)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
            }
            if pending > 0 {
                TokenPill(text: fillCopy(ContractCopy.filesGroupPending, ["count": "\(pending)"]),
                          color: \.statusWarning, bg: \.statusWarningBg)
            }
            if errors > 0 {
                TokenPill(text: fillCopy(ContractCopy.filesGroupErrors, ["count": "\(errors)"]),
                          color: \.statusError, bg: \.statusErrorBg)
            }
            LinkButton(ContractCopy.filesFolderDetails) { model.nav.openFolder(group.syncFolder) }
        }
    }
}

/// A file's status: a quiet check when synced, its pill otherwise.
private struct FileStatusMark: View {
    @Environment(\.tokens) private var tokens
    let file: TrackedFile

    var body: some View {
        if file.status == .synced {
            Icon(name: .check, size: 10, weight: .bold)
                .foregroundStyle(tokens.statusSuccess)
                .help(ContractCopy.fileStatusSynced)
                .frame(width: 18)
        } else {
            StatusPill(style: StatusStyles.file(file.status, reason: file.fail_reason))
        }
    }
}

/// A file in the tree: its name, status, size and when it last changed.
private struct FileTreeRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let file: TrackedFile
    let indent: CGFloat
    let selected: Bool
    let onSelect: (TrackedFile) -> Void

    var body: some View {
        let changed = formatTimeAgo(file.last_modified, now: model.tick.now)
        HStack(spacing: 8) {
            Icon(name: .file, size: 12).foregroundStyle(tokens.textMuted)
            Text(basename(file.relative_path))
                .font(.system(size: Metrics.fontBody))
                .foregroundStyle(tokens.textPrimary)
                .lineLimit(1).truncationMode(.middle)
            Spacer(minLength: 8)
            FileStatusMark(file: file)
            Text(formatSize(file.file_size))
                .font(.system(size: Metrics.fontCaption).monospacedDigit())
                .foregroundStyle(tokens.textMuted)
                .frame(width: 64, alignment: .trailing)
            Text(changed.label)
                .font(.system(size: Metrics.fontCaption).monospacedDigit())
                .foregroundStyle(tokens.textFaint)
                .help(changed.tooltip)
                .frame(width: 56, alignment: .trailing)
        }
        .padding(.vertical, 5)
        .padding(.leading, indent + 16)
        .padding(.trailing, 12)
        .contentShape(Rectangle())
        .rowHighlight(selected: selected)
        // The pick lands on the first click; a double-click also reveals.
        .onTapGesture { onSelect(file) }
        .simultaneousGesture(TapGesture(count: 2).onEnded { model.reveal(file) })
    }
}

/// A file in a search's or a filter's list: its name over where it sits, its
/// status and size. Return or Space picks it, as in the tree.
private struct FileListRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let file: TrackedFile
    let location: String
    let selected: Bool
    let onSelect: (TrackedFile) -> Void

    var body: some View {
        HStack(spacing: 10) {
            Icon(name: .file, size: 12).foregroundStyle(tokens.textMuted)
            VStack(alignment: .leading, spacing: 2) {
                Text(basename(file.relative_path))
                    .font(.system(size: Metrics.fontBody))
                    .foregroundStyle(tokens.textPrimary)
                    .lineLimit(1).truncationMode(.middle)
                Text(location)
                    .font(.system(size: Metrics.fontCaption))
                    .foregroundStyle(tokens.textMuted)
                    .lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 8)
            FileStatusMark(file: file)
            Text(formatSize(file.file_size))
                .font(.system(size: Metrics.fontCaption).monospacedDigit())
                .foregroundStyle(tokens.textMuted)
                .frame(width: 64, alignment: .trailing)
        }
        .padding(.horizontal, 16).padding(.vertical, 7)
        .contentShape(Rectangle())
        .rowHighlight(selected: selected)
        .focusable()
        .onKeyPress(.space) { onSelect(file); return .handled }
        .onKeyPress(.return) { onSelect(file); return .handled }
        // The pick lands on the first click; a double-click also reveals.
        .onTapGesture { onSelect(file) }
        .simultaneousGesture(TapGesture(count: 2).onEnded { model.reveal(file) })
    }
}

extension AppModel {
    /// Shows a file in Finder: a double-click on its row and the inspector's
    /// button. A refusal (only the daemon's config lookup can fail) is
    /// logged, not shown.
    fileprivate func reveal(_ file: TrackedFile) {
        let client = client
        Task {
            do { try await client.openFileInExplorer(folderId: file.sync_folder, relativePath: file.relative_path) }
            catch { Log.warn("reveal file: \(error)") }
        }
    }
}

// MARK: - Inspector

/// The picked file: this device's copy, what this device last sent or
/// received of it, and what can be done with it. "Delete on every device"
/// shows once the file has a relay-side record, and is off while that record
/// reads `pending_delete` or a delete is out.
private struct FileInspector: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let scope: FileScope
    let ref: FileRef
    @State private var confirmingDelete = false

    var body: some View {
        if let file = model.files.index.file(ref) {
            content(file)
        } else {
            EmptyState(icon: .file, title: ContractCopy.filesNotFoundTitle, description: ContractCopy.filesNotFoundBody)
        }
    }

    private func content(_ file: TrackedFile) -> some View {
        let remote = model.files.remote[ref]
        return VStack(alignment: .leading, spacing: 16) {
            InspectorHeader(icon: .file, name: basename(ref.path),
                            location: fileLocation(ref, scope: scope, config: model.config))
            HStack(spacing: 8) {
                StatusPill(style: StatusStyles.file(file.status, reason: file.fail_reason))
                // The daemon reports a status per transfer, not bytes moved,
                // so a moving file gets a bar without a percentage.
                if file.status == .uploading || file.status == .downloading {
                    IndeterminateBar().frame(maxWidth: 140)
                }
            }
            if FileFilter.errors.matches(file.status) { failure(file) }
            InspectorGroup(ContractCopy.filesOnThisDevice) {
                KeyValueRow(ContractCopy.filesSize, value: formatSize(file.file_size))
                KeyValueRow(ContractCopy.filesModified, value: formatDateTime(file.last_modified))
            }
            InspectorGroup(ContractCopy.filesOnTheRelay) {
                if let remote, !remote.remote_hash.isEmpty {
                    KeyValueRow(ContractCopy.filesContentHash, value: String(remote.remote_hash.prefix(8)),
                                mono: true, selectable: true, tooltip: remote.remote_hash)
                    let synced = formatTimeAgo(remote.synced_at, now: model.tick.now)
                    if !synced.label.isEmpty {
                        KeyValueRow(ContractCopy.filesLastSynced, value: synced.label, tooltip: synced.tooltip)
                    }
                } else {
                    Text(ContractCopy.filesNotOnRelay)
                        .font(.system(size: Metrics.fontLabel))
                        .foregroundStyle(tokens.textMuted)
                }
            }
            actions(file, remote: remote)
        }
    }

    /// Why the file isn't synced: its reason when the daemon recorded one,
    /// with the raw error under it for a closer look. A too-large file waits
    /// rather than fails, so its box reads as a warning.
    private func failure(_ file: TrackedFile) -> some View {
        let tooLarge = isTooLarge(status: file.status, reason: file.fail_reason)
        let title = file.fail_reason.map { FailReasonCopy.label($0, limit: model.relay.maxFileSize) }
            ?? ContractCopy.filesFailedTitle
        return VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.system(size: Metrics.fontLabel, weight: .medium))
                .foregroundStyle(tooLarge ? tokens.statusWarning : tokens.statusError)
            Text(tooLarge ? ContractCopy.filesTooLargeBody : ContractCopy.filesFailedBody)
                .font(.system(size: Metrics.fontCaption))
                .foregroundStyle(tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            if file.fail_reason != nil, let detail = file.fail_detail, !detail.isEmpty {
                Text(detail)
                    .font(.system(size: Metrics.fontCaption, design: .monospaced))
                    .foregroundStyle(tokens.textMuted)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(tooLarge ? tokens.statusWarningBg : tokens.statusErrorBg)
        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
    }

    @ViewBuilder
    private func actions(_ file: TrackedFile, remote: RemoteFileStateInfo?) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Button { model.reveal(file) } label: {
                IconLabel(ContractCopy.filesRevealInFinder, icon: .external).frame(maxWidth: .infinity)
            }
            .buttonStyle(SecondaryButtonStyle())
            if let remote, !remote.remote_hash.isEmpty {
                let busy = model.files.isDeleting(ref)
                    || remote.status == .pendingDelete || file.status == .pendingDelete
                if confirmingDelete {
                    deleteConfirm(busy: busy)
                } else {
                    Button { confirmingDelete = true } label: {
                        IconLabel(ContractCopy.filesDelete, icon: .trash).frame(maxWidth: .infinity)
                    }
                    .buttonStyle(DangerButtonStyle())
                    .disabled(busy)
                }
            }
        }
    }

    /// The question, the daemon's refusal when there is one, and the two
    /// buttons. An accepted delete closes the inspector; the file leaves the
    /// list on the daemon's push.
    private func deleteConfirm(busy: Bool) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(deleteQuestion(basename(ref.path), devices: model.devices.deviceCount(ref.folderId)))
                .font(.system(size: Metrics.fontLabel, weight: .medium))
                .foregroundStyle(tokens.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            if let error = model.files.deleteErrors[ref] { InlineError(message: error) }
            HStack(spacing: 8) {
                Button(ContractCopy.folderPageConfirm) {
                    Task {
                        if await model.files.delete(ref), model.nav.selectedFile == ref {
                            model.nav.selectedFile = nil
                        }
                    }
                }
                .buttonStyle(DangerButtonStyle())
                .disabled(busy)
                Button(ContractCopy.folderPageCancel) {
                    confirmingDelete = false
                    model.files.dismissDeleteError(ref)
                }
                .buttonStyle(GhostButtonStyle())
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tokens.statusErrorBg)
        .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusControl))
    }
}
