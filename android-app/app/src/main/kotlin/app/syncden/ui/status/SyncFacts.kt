package app.syncden.ui.status

import app.syncden.contract.BillingMeResponse
import app.syncden.contract.ConfigDamage
import app.syncden.contract.FolderInfo
import app.syncden.contract.FolderWatchStatus
import app.syncden.contract.RelayStatusInfo
import app.syncden.ui.QueueLists

/**
 * What the app knows that Home judges from: this device's folders in config
 * order, the [damage] that kept the configuration unread, each folder's watch
 * status, the relay's status, the listed queue rows and the account's [plan].
 * The issues, the status card and the folder marks are derived from these alone.
 */
data class SyncFacts(
    val folders: List<FolderInfo> = emptyList(),
    val damage: ConfigDamage? = null,
    val statuses: Map<String, FolderWatchStatus> = emptyMap(),
    val relay: RelayStatusInfo? = null,
    val queue: QueueLists = QueueLists(),
    val plan: BillingMeResponse? = null,
) {
    /** The name [id]'s folder goes by, or [id] itself for a folder no longer configured. */
    fun nameOf(id: String): String = folders.firstOrNull { it.id == id }?.name ?: id

    /** The configured folders whose watch status is [status], in config order. */
    fun folderIdsWatching(status: String): List<String> =
        folders.map { it.id }.filter { statuses[it]?.status == status }

    /** [folderId]'s row state. */
    fun markOf(folderId: String): FolderMark =
        folderMark(statuses[folderId], relay?.status, queue.rows(folderId))
}

/** The name a folder goes by on screen: its description, else its id. */
val FolderInfo.name: String
    get() = description.ifEmpty { id }
