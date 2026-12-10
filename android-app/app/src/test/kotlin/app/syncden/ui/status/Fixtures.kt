package app.syncden.ui.status

import app.syncden.contract.FailReason
import app.syncden.contract.FileEventType
import app.syncden.contract.FileStatus
import app.syncden.contract.FolderInfo
import app.syncden.contract.FolderMode
import app.syncden.contract.FolderWatchStatus
import app.syncden.contract.PendingDownload
import app.syncden.contract.PendingUpload
import app.syncden.contract.RelayErrorInfo
import app.syncden.contract.RelayStatusInfo
import app.syncden.ui.OrderedRows
import app.syncden.ui.QueueLists
import app.syncden.ui.queueKey

internal fun folder(id: String, description: String = "") =
    FolderInfo(
        id = id,
        path = "/storage/emulated/0/$id",
        description = description,
        ignore = emptyList(),
        mode = FolderMode.Except,
        include = emptyList(),
    )

internal fun relay(
    status: String,
    offlineReason: String? = null,
    offlineSince: String? = null,
    errorCode: String? = null,
    maxFileSize: Long? = null,
) = RelayStatusInfo(
    status = status,
    device_id = "phone",
    relay_url = "https://relay.example",
    offline_reason = offlineReason,
    offline_since = offlineSince,
    error = errorCode?.let { RelayErrorInfo(code = it, message = "refused: $it", detail = "") },
    peer_count = 0,
    authenticated = true,
    max_file_size = maxFileSize,
    upgrade_raises_max_file_size = false,
)

internal fun watch(folderId: String, status: String, reason: String? = null) =
    FolderWatchStatus(folder_id = folderId, status = status, reason = reason)

internal fun upload(
    folderId: String,
    identity: String,
    status: FileStatus = FileStatus.Pending,
    reason: FailReason? = null,
) = PendingUpload(
    folder_id = folderId,
    file_path = "dir/$identity.txt",
    event_type = FileEventType.Modified,
    file_identity_id = identity,
    file_size = 2048,
    status = status,
    fail_reason = reason,
    updated_at = "2026-10-01T00:00:00Z",
)

/** An upload parked over the plan's per-file limit. */
internal fun tooLargeUpload(folderId: String, identity: String) =
    upload(folderId, identity, FileStatus.ErrorUpload, FailReason.FileTooLarge)

internal fun download(folderId: String, identity: String, status: FileStatus = FileStatus.Downloading) =
    PendingDownload(
        folder_id = folderId,
        file_path = "$identity.txt",
        file_identity_id = identity,
        status = status,
        updated_at = "2026-10-01T00:00:00Z",
    )

internal fun queueOf(uploads: List<PendingUpload> = emptyList(), downloads: List<PendingDownload> = emptyList()) =
    QueueLists(
        uploads = OrderedRows<PendingUpload>().seated(uploads, 1uL) { it.queueKey },
        downloads = OrderedRows<PendingDownload>().seated(downloads, 1uL) { it.queueKey },
    )

/** Two folders, connected, every folder watched, nothing queued: up to date. */
internal fun calmFacts(
    folders: List<FolderInfo> = listOf(folder("tesis"), folder("notes")),
    relayStatus: RelayStatusInfo? = relay("connected"),
    statuses: List<FolderWatchStatus> = folders.map { watch(it.id, "watching") },
    queue: QueueLists = QueueLists(),
) = SyncFacts(
    folders = folders,
    statuses = statuses.associateBy { it.folder_id },
    relay = relayStatus,
    queue = queue,
)
