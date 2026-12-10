import Foundation

/// The one expansion / identity key of a tree node, `"<syncFolder>:<path>"`.
/// A root's path is empty and a child's is at least one non-empty segment, so
/// a root's key never collides with a child's.
public func treeKey(folder: String, path: String) -> String {
    "\(folder):\(path)"
}

/// One node in the file tree: a folder (a tracked directory carries its row
/// in `file`) or a leaf carrying a file's payload `T`. `id` is its `treeKey`.
public final class TreeNode<T>: Identifiable {
    public let id: String
    public let name: String
    public let path: String
    public let syncFolder: String
    /// Set once a directory row or a descendant shows the path is a folder.
    public var isFolder: Bool
    public var children: [TreeNode<T>] = []
    public var file: T?

    public init(syncFolder: String, path: String, name: String, isFolder: Bool, file: T? = nil) {
        self.syncFolder = syncFolder
        self.path = path
        self.name = name
        self.isFolder = isFolder
        self.file = file
        self.id = treeKey(folder: syncFolder, path: path)
    }
}

/// Builds a folder tree grouped by sync folder, then by path segments. Roots
/// and children sort by `byName`, folders first among children.
///
/// `isDirectoryFor` marks an item as a directory, so its row becomes the
/// folder node for its path. Every path is one node.
public func buildFileTree<T>(
    _ items: [T],
    pathFor: (T) -> String,
    folderFor: (T) -> String,
    isDirectoryFor: (T) -> Bool = { _ in false }
) -> [TreeNode<T>] {
    var roots: [String: TreeNode<T>] = [:]

    for item in items {
        let folder = folderFor(item)
        let root = roots[folder] ?? {
            let node = TreeNode<T>(syncFolder: folder, path: "", name: folder, isFolder: true)
            roots[folder] = node
            return node
        }()

        let segments = pathFor(item).split(separator: "/").map(String.init)
        let isDirectory = isDirectoryFor(item)
        var current = root
        var accumulated = ""
        for (index, segment) in segments.enumerated() {
            accumulated = accumulated.isEmpty ? segment : "\(accumulated)/\(segment)"
            let isLeaf = index == segments.count - 1
            // Every segment but the last is a folder; the last is one iff this
            // row is a directory.
            let isFolder = !isLeaf || isDirectory
            let node: TreeNode<T>
            if let existing = current.children.first(where: { $0.name == segment }) {
                if isFolder { existing.isFolder = true }
                node = existing
            } else {
                node = TreeNode<T>(syncFolder: folder, path: accumulated, name: segment, isFolder: isFolder,
                                   file: isLeaf && !isDirectory ? item : nil)
                current.children.append(node)
            }
            if isLeaf && isDirectory { node.file = item }  // carry the directory's own tracked metadata
            current = node
        }
    }

    let sortedRoots = roots.values.sorted(by: byName)
    for root in sortedRoots { sortChildren(root) }
    return sortedRoots
}

/// The tree's name order: `localizedCompare`, with a tie between distinct
/// names broken on the strings' own order so the sort is deterministic.
private func byName<T>(_ lhs: TreeNode<T>, _ rhs: TreeNode<T>) -> Bool {
    switch lhs.name.localizedCompare(rhs.name) {
    case .orderedAscending: return true
    case .orderedDescending: return false
    case .orderedSame: return lhs.name < rhs.name
    }
}

private func sortChildren<T>(_ node: TreeNode<T>) {
    node.children.sort { lhs, rhs in
        if lhs.isFolder != rhs.isFolder { return lhs.isFolder && !rhs.isFolder }
        return byName(lhs, rhs)
    }
    for child in node.children where child.isFolder { sortChildren(child) }
}

/// Every folder key, recursively (the expand-all set).
public func allFolderKeys<T>(_ roots: [TreeNode<T>]) -> [String] {
    var keys: [String] = []
    func walk(_ node: TreeNode<T>) {
        guard node.isFolder else { return }
        keys.append(node.id)
        for child in node.children { walk(child) }
    }
    for root in roots { walk(root) }
    return keys
}

/// The rows a tree shows, in order, each with how deep it sits: every node
/// of `nodes`, and the children of each folder whose key `expanded` holds.
/// A phone draws a tree as these flat rows in one list.
public func visibleRows<T>(
    _ nodes: [TreeNode<T>], expanded: Set<String>, depth: Int = 0
) -> [(node: TreeNode<T>, depth: Int)] {
    var rows: [(node: TreeNode<T>, depth: Int)] = []
    for node in nodes {
        rows.append((node, depth))
        if node.isFolder, expanded.contains(node.id) {
            rows += visibleRows(node.children, expanded: expanded, depth: depth + 1)
        }
    }
    return rows
}
