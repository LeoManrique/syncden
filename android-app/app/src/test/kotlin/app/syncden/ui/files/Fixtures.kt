package app.syncden.ui.files

import app.syncden.contract.FailReason
import app.syncden.contract.FileStatus
import app.syncden.contract.FolderInfo
import app.syncden.contract.FolderMode
import app.syncden.contract.TrackedFile

fun tracked(
    path: String,
    folder: String = "docs",
    status: FileStatus = FileStatus.Synced,
    directory: Boolean = false,
    reason: FailReason? = null,
) = TrackedFile(
    id = 1uL,
    relative_path = path,
    sync_folder = folder,
    status = status,
    file_size = if (directory) 0 else 10,
    last_modified = "2026-10-03T00:00:00Z",
    file_hash = if (directory) "" else "abc",
    retry_count = 0,
    is_directory = if (directory) true else null,
    fail_reason = reason,
)

fun folder(id: String, name: String = "") =
    FolderInfo(id = id, path = "/storage/$id", description = name, ignore = emptyList(), mode = FolderMode.Except, include = emptyList())

/** The names of [nodes], in order. */
fun names(nodes: List<TreeNode>): List<String> = nodes.map { it.name }
