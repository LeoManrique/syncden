package app.syncden.ui.files

import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.listSaver
import app.syncden.contract.ContractCopy
import app.syncden.contract.FileStatus
import app.syncden.contract.FolderInfo
import app.syncden.contract.TrackedFile
import app.syncden.ui.dirname
import app.syncden.ui.status.name

/**
 * A file among every folder's: its folder and its path inside it. Two
 * folders can hold the same path, so neither one alone names a file.
 */
data class FileRef(val folderId: String, val path: String) {
    /** The tree keys of the directories the file sits in, outermost first: what opens to show it. */
    val directoryKeys: List<String>
        get() {
            var directory = ""
            return dirname(path).split('/').filter { it.isNotEmpty() }.map { segment ->
                directory = if (directory.isEmpty()) segment else "$directory/$segment"
                treeKey(folderId, directory)
            }
        }

    companion object {
        fun of(file: TrackedFile): FileRef = FileRef(file.sync_folder, file.relative_path)

        /** Keeps a pick, or none, across a rotation and process death. */
        val Saver: Saver<FileRef?, Any> = listSaver(
            save = { ref -> listOfNotNull(ref?.folderId, ref?.path) },
            restore = { parts -> if (parts.size == 2) FileRef(parts[0], parts[1]) else null },
        )
    }
}

/** Which files the browser lists. */
enum class FileFilter(val title: String) {
    All(ContractCopy.filesFilterAll),
    Pending(ContractCopy.filesFilterPending),
    Errors(ContractCopy.filesFilterErrors),
    ;

    /**
     * Pending is what waits or moves, a delete not yet announced included;
     * Errors is what keeps failing or is too large for the plan. Ignored and
     * synced files are only under All. Exhaustive, with no fallback.
     */
    fun matches(status: FileStatus): Boolean =
        when (this) {
            All -> true
            Pending -> when (status) {
                FileStatus.Pending, FileStatus.PendingDelete, FileStatus.Uploading, FileStatus.Downloading -> true
                FileStatus.Synced, FileStatus.ErrorUpload, FileStatus.ErrorDownload, FileStatus.ErrorSave, FileStatus.Ignored -> false
            }
            Errors -> when (status) {
                FileStatus.ErrorUpload, FileStatus.ErrorDownload, FileStatus.ErrorSave -> true
                FileStatus.Synced, FileStatus.Pending, FileStatus.PendingDelete, FileStatus.Uploading, FileStatus.Downloading,
                FileStatus.Ignored,
                -> false
            }
        }
}

/**
 * The browser's [rows], indexed once per read that changed them: each
 * folder's tree, the files without their directories, each file by its folder
 * and path, and how many files each filter matches in each folder.
 */
class FileIndex(val rows: List<TrackedFile>) {
    // Each folder's tree, by the folder's id.
    private val trees: Map<String, TreeNode> = buildFileTree(rows).associateBy { it.syncFolder }

    /** The files, directories left out: what the list, the search, the counts and the details cover. */
    val leaves: List<TrackedFile> = rows.filter { it.is_directory != true }

    // The first row of a path wins, as in the tree.
    private val byRef: Map<FileRef, TrackedFile> =
        buildMap { for (file in leaves) putIfAbsent(FileRef.of(file), file) }

    private val counts: Map<String, Map<FileFilter, Int>> =
        buildMap<String, MutableMap<FileFilter, Int>> {
            for (file in leaves) {
                val folder = getOrPut(file.sync_folder) { mutableMapOf() }
                for (filter in FileFilter.entries) {
                    if (filter.matches(file.status)) folder.merge(filter, 1, Int::plus)
                }
            }
        }

    fun file(ref: FileRef): TrackedFile? = byRef[ref]

    /** How many files [filter] matches in [folderId], or in every folder with `null`. */
    fun count(filter: FileFilter, folderId: String? = null): Int =
        if (folderId != null) {
            counts[folderId]?.get(filter) ?: 0
        } else {
            counts.values.sumOf { it[filter] ?: 0 }
        }

    /**
     * The Files tab's groups: one per folder, in [folders]' order and under
     * the folder's name, its rows' tree inside. A folder with no rows yet
     * gets an empty group.
     */
    fun groups(folders: List<FolderInfo>): List<TreeNode> =
        folders.map { folder ->
            TreeNode(folder.id, path = "", name = folder.name, isFolder = true, children = trees[folder.id]?.children.orEmpty())
        }

    companion object {
        val Empty = FileIndex(emptyList())
    }
}
