import Foundation

/// What a file browser shows: every folder's files (the Files page) or one
/// folder's (its page's Files tab).
public enum FileScope: Hashable, Sendable {
    case all
    case folder(String)

    /// The daemon's `?folder=`: empty asks for every folder.
    public var folderQuery: String {
        switch self {
        case .all: return ""
        case let .folder(id): return id
        }
    }

    public func contains(_ folderId: String) -> Bool {
        switch self {
        case .all: return true
        case let .folder(id): return id == folderId
        }
    }
}

/// A file among every folder's: its folder and its path inside it. Two
/// folders can hold the same path, so neither one alone names a file.
public struct FileRef: Hashable, Sendable {
    public let folderId: String
    public let path: String

    public init(folderId: String, path: String) {
        self.folderId = folderId
        self.path = path
    }
}

extension FileRef {
    public init(_ file: TrackedFile) {
        self.init(folderId: file.sync_folder, path: file.relative_path)
    }

    /// The tree keys of the directories the file sits in, outermost first:
    /// what opens to show it.
    public var directoryKeys: [String] {
        var keys: [String] = []
        var directory = ""
        for segment in dirname(path).split(separator: "/") {
            directory = directory.isEmpty ? String(segment) : "\(directory)/\(segment)"
            keys.append(treeKey(folder: folderId, path: directory))
        }
        return keys
    }
}

/// Which files a browser lists.
public enum FileFilter: CaseIterable, Hashable, Sendable {
    case all, pending, errors

    public var title: String {
        switch self {
        case .all: return ContractCopy.filesFilterAll
        case .pending: return ContractCopy.filesFilterPending
        case .errors: return ContractCopy.filesFilterErrors
        }
    }

    /// Pending is what waits or moves, a delete not yet announced included;
    /// Errors is what keeps failing or is too large for the plan. Ignored and
    /// synced files are only under All.
    public func matches(_ status: FileStatus) -> Bool {
        switch self {
        case .all:
            return true
        case .pending:
            switch status {
            case .pending, .pendingDelete, .uploading, .downloading: return true
            case .synced, .errorUpload, .errorDownload, .errorSave, .ignored: return false
            }
        case .errors:
            switch status {
            case .errorUpload, .errorDownload, .errorSave: return true
            case .synced, .pending, .pendingDelete, .uploading, .downloading, .ignored: return false
            }
        }
    }
}

/// A browser's rows, indexed once per change of them rather than once per
/// render: each folder's tree, the files without their directories, each
/// file by its folder and path, and how many files each filter matches in
/// each folder.
public struct FileIndex {
    /// Each folder's tree, by the folder's id.
    public let trees: [String: TreeNode<TrackedFile>]
    /// The files, directories left out: what the list, the search, the
    /// counts and the inspector cover.
    public let leaves: [TrackedFile]
    private let byRef: [FileRef: TrackedFile]
    private let counts: [String: [FileFilter: Int]]

    /// Built on each read: the trees are reference types, so one shared
    /// instance could not cross actors.
    public static var empty: FileIndex { FileIndex([]) }

    public init(_ rows: [TrackedFile]) {
        let roots = buildFileTree(rows, pathFor: { $0.relative_path }, folderFor: { $0.sync_folder },
                                  isDirectoryFor: { $0.is_directory ?? false })
        trees = Dictionary(roots.map { ($0.syncFolder, $0) }, uniquingKeysWith: { first, _ in first })
        leaves = rows.filter { !($0.is_directory ?? false) }
        byRef = Dictionary(leaves.map { (FileRef($0), $0) }, uniquingKeysWith: { first, _ in first })
        var counts: [String: [FileFilter: Int]] = [:]
        for file in leaves {
            for filter in FileFilter.allCases where filter.matches(file.status) {
                counts[file.sync_folder, default: [:]][filter, default: 0] += 1
            }
        }
        self.counts = counts
    }

    public func file(_ ref: FileRef) -> TrackedFile? {
        byRef[ref]
    }

    /// How many files `filter` matches in `folderId`, or in every folder for
    /// nil.
    public func count(_ filter: FileFilter, in folderId: String? = nil) -> Int {
        if let folderId { return counts[folderId]?[filter] ?? 0 }
        return counts.values.reduce(0) { $0 + ($1[filter] ?? 0) }
    }

    /// The Files page's groups: one per folder, in `folders`' order and under
    /// the folder's name, its rows' tree inside. A folder with no rows yet
    /// gets an empty group.
    public func groups(_ folders: [FolderInfo]) -> [TreeNode<TrackedFile>] {
        folders.map { folder in
            let group = TreeNode<TrackedFile>(syncFolder: folder.id, path: "", name: folder.name, isFolder: true)
            group.children = trees[folder.id]?.children ?? []
            return group
        }
    }
}
