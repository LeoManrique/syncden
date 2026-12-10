import SwiftUI
import SyncdenKit

/// The Files tab: one tree per folder, or one flat list while a search or the
/// Pending or Errors filter is on. The files are watched while the tab shows
/// and the app is not in the background; the rows stay in between.
struct FilesPage: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    @State private var tree = FileTreeState()
    @State private var query = ""
    @State private var filter: FileFilter = .all
    @State private var shown = false
    /// The file the sheet shows: the pick, kept while the sheet slides away
    /// after the pick is dropped.
    @State private var sheetFile: FileRef?

    var body: some View {
        let files = model.files
        List {
            if !files.loaded {
                placeholder
            } else if !model.config.folders.isEmpty {
                if filter == .all, needle.isEmpty {
                    groups
                } else {
                    matches
                }
            }
        }
        .overlay { empty }
        .searchable(text: $query, prompt: ContractCopy.filesSearchAll)
        .safeAreaBar(edge: .top) { filters }
        .navigationTitle(ContractCopy.shellPageFiles)
        .navigationSubtitle(ContractCopy.filesSubtitleAll)
        .sheet(isPresented: pickShown) {
            if let ref = sheetFile {
                FileDetails(ref: ref)
                    .presentationDetents([.medium, .large])
                    .presentationDragIndicator(.visible)
            }
        }
        .onAppear { shown = true }
        .onDisappear {
            shown = false
            files.close(.all, keepsRows: true)
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background { files.close(.all, keepsRows: true) }
        }
        .task(id: watching) {
            if watching { await files.open(.all) }
        }
        // Every group starts open, a folder added later included.
        .onChange(of: model.config.folders.map(\.id), initial: true) { _, ids in tree.meet(ids) }
        // A file picked from elsewhere shows in its open group and
        // directories.
        .onChange(of: model.nav.pickedFile, initial: true) { _, file in
            guard let file else { return }
            sheetFile = file
            tree.reveal(file)
        }
    }

    /// The tab's root shows with the app out of the background.
    private var watching: Bool {
        shown && scenePhase != .background
    }

    private var needle: String {
        query.trimmingCharacters(in: .whitespaces).lowercased()
    }

    private var pickShown: Binding<Bool> {
        Binding(get: { model.nav.pickedFile != nil }, set: { if !$0 { model.nav.pickedFile = nil } })
    }

    /// A spinner until the first read lands, or its failure with Retry.
    @ViewBuilder
    private var placeholder: some View {
        let files = model.files
        if let error = files.error {
            VStack(alignment: .leading, spacing: 8) {
                Text(error).foregroundStyle(.red)
                Button(ContractCopy.filesRetry) { Task { await files.retry() } }
                    .disabled(files.loading)
            }
        } else {
            ProgressView().frame(maxWidth: .infinity)
        }
    }

    /// No folder to list, or nothing the search or filter matches.
    @ViewBuilder
    private var empty: some View {
        if model.files.loaded {
            if model.config.folders.isEmpty {
                ContentUnavailableView(ContractCopy.filesEmptyTitle, systemImage: IconName.file.systemName)
            } else if filter != .all || !needle.isEmpty, matching.isEmpty {
                // The filter's own words only while no search narrows it.
                ContentUnavailableView(
                    needle.isEmpty && filter == .errors ? ContractCopy.filesNoErrorsAll : ContractCopy.filesNoMatch,
                    systemImage: IconName.search.systemName,
                    description: needle.isEmpty && filter == .pending ? Text(ContractCopy.filesNoPending) : nil
                )
            }
        }
    }

    /// All, Pending and Errors, each with its count across every folder.
    private var filters: some View {
        let index = model.files.index
        return FilterChips {
            ForEach(FileFilter.allCases, id: \.self) { option in
                FilterChip(label: option.title, count: index.count(option), selected: filter == option) {
                    filter = option
                }
            }
        }
    }

    /// The count with Expand All and Collapse All, then a group per folder.
    @ViewBuilder
    private var groups: some View {
        let index = model.files.index
        let groups = index.groups(model.config.folders)
        let keys = allFolderKeys(groups)
        HStack(spacing: 16) {
            Text(fileCount(index.leaves.count)).foregroundStyle(.secondary)
            Spacer()
            Button(ContractCopy.filesExpandAll) { tree.expanded = Set(keys) }
            Button(ContractCopy.filesCollapseAll) { tree.expanded = [] }
        }
        .font(.footnote)
        .buttonStyle(.borderless)
        .listRowBackground(Color.clear)
        .listRowInsets(EdgeInsets(top: 0, leading: 4, bottom: 0, trailing: 4))
        ForEach(groups) { group in
            Section {
                GroupHeader(group: group, index: index, tree: tree)
                if tree.expanded.contains(group.id) {
                    ForEach(visibleRows(group.children, expanded: tree.expanded), id: \.node.id) { row in
                        if row.node.isFolder {
                            DirectoryRow(node: row.node, depth: row.depth, tree: tree)
                        } else if let file = row.node.file {
                            FileRow(file: file, depth: row.depth)
                        }
                    }
                }
            }
        }
    }

    /// The files of every folder the search and the filter match, a path
    /// matching anywhere inside its folder, ignoring case.
    private var matching: [TrackedFile] {
        model.files.index.leaves.filter {
            filter.matches($0.status) && (needle.isEmpty || $0.relative_path.lowercased().contains(needle))
        }
    }

    private var matches: some View {
        ForEach(matching, id: \.id) { file in
            MatchRow(file: file)
        }
    }
}

/// Which folders and directories are open on the Files tab, kept while
/// another tab shows. A folder's group opens the first time the tab meets
/// it; a group closed after that stays closed.
@Observable
final class FileTreeState {
    var expanded: Set<String> = []
    private var met: Set<String> = []

    /// Opens the groups of the folders not met before.
    func meet(_ folderIds: [String]) {
        for id in folderIds where !met.contains(id) {
            met.insert(id)
            expanded.insert(treeKey(folder: id, path: ""))
        }
    }

    func toggle(_ key: String) {
        if expanded.contains(key) { expanded.remove(key) } else { expanded.insert(key) }
    }

    /// Opens what holds `file`: its folder's group and every directory over
    /// it.
    func reveal(_ file: FileRef) {
        expanded.insert(treeKey(folder: file.folderId, path: ""))
        expanded.formUnion(file.directoryKeys)
    }
}
