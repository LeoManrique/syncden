package app.syncden.ui.files

import app.syncden.contract.TrackedFile
import java.text.Collator

/**
 * The one expansion and identity key of a tree node, `<syncFolder>:<path>`.
 * A group's path is empty and a child's is never, so the two never collide.
 */
fun treeKey(folder: String, path: String): String = "$folder:$path"

/**
 * One node of the file tree: a folder, which may itself be a tracked
 * directory carrying its row in [file], or a file carrying its row.
 * [children] are folders first, then by name. Compared by identity.
 */
class TreeNode(
    val syncFolder: String,
    val path: String,
    val name: String,
    val isFolder: Boolean,
    val children: List<TreeNode> = emptyList(),
    val file: TrackedFile? = null,
) {
    val key: String = treeKey(syncFolder, path)
}

/**
 * The rows as a tree per folder, each root named by the folder's id, then by
 * path segments, sorted once here. Every path is one node, and a directory row
 * always resolves to a folder node, even when a file row shares its path.
 */
fun buildFileTree(rows: List<TrackedFile>): List<TreeNode> {
    val roots = LinkedHashMap<String, NodeBuilder>()
    for (row in rows) {
        val folder = row.sync_folder
        val isDirectory = row.is_directory == true
        // Wire paths are "/"-joined; empty segments are dropped.
        val segments = row.relative_path.split('/').filter { it.isNotEmpty() }
        var current = roots.getOrPut(folder) { NodeBuilder(folder, path = "", name = folder, isFolder = true) }
        var path = ""
        segments.forEachIndexed { index, segment ->
            path = if (path.isEmpty()) segment else "$path/$segment"
            val isLeaf = index == segments.lastIndex
            // Every segment but the last is a folder; the last is one iff the row is a directory.
            val isFolder = !isLeaf || isDirectory
            val node = current.children.getOrPut(segment) {
                NodeBuilder(folder, path, segment, isFolder, file = if (isLeaf && !isDirectory) row else null)
            }
            if (isFolder) node.isFolder = true
            // A directory's node carries its own tracked row.
            if (isLeaf && isDirectory) node.file = row
            current = node
        }
    }
    val order = NameOrder()
    return roots.values.map { it.build(order) }.sortedWith(order)
}

/** Every folder key under [roots], themselves included: the Expand All set. */
fun allFolderKeys(roots: List<TreeNode>): Set<String> =
    buildSet {
        fun walk(node: TreeNode) {
            if (!node.isFolder) return
            add(node.key)
            node.children.forEach(::walk)
        }
        roots.forEach(::walk)
    }

/** A node as the tree lists it, [level] 0 for a root. */
class TreeRow(val node: TreeNode, val level: Int)

/** The nodes that show, top to bottom: each root, and the children of every open folder. */
fun visibleRows(roots: List<TreeNode>, expanded: Set<String>): List<TreeRow> =
    buildList {
        fun walk(node: TreeNode, level: Int) {
            add(TreeRow(node, level))
            if (node.isFolder && node.key in expanded) node.children.forEach { walk(it, level + 1) }
        }
        roots.forEach { walk(it, 0) }
    }

/** A node while the tree is built: its children by name. */
private class NodeBuilder(
    val syncFolder: String,
    val path: String,
    val name: String,
    var isFolder: Boolean,
    var file: TrackedFile? = null,
) {
    val children = LinkedHashMap<String, NodeBuilder>()

    /** The finished node, its children folders first, then by [order]. */
    fun build(order: NameOrder): TreeNode {
        val built = children.values.map { it.build(order) }
            .sortedWith(compareByDescending<TreeNode> { it.isFolder }.then(order))
        return TreeNode(syncFolder, path, name, isFolder, built, file)
    }
}

/**
 * The one name order of the tree: the locale's collation with case and
 * accents significant, ties broken on the strings' own order. A collator is
 * not thread-safe, so each build makes its own.
 */
private class NameOrder : Comparator<TreeNode> {
    private val collator = Collator.getInstance()

    override fun compare(a: TreeNode, b: TreeNode): Int {
        val order = collator.compare(a.name, b.name)
        return if (order != 0) order else a.name.compareTo(b.name)
    }
}
