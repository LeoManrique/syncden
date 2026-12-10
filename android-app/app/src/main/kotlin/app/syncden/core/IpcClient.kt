package app.syncden.core

import app.syncden.contract.AccountDevicesResponse
import app.syncden.contract.AddFolderRequest
import app.syncden.contract.AuthStatusInfo
import app.syncden.contract.BillingMeResponse
import app.syncden.contract.ConfigResponse
import app.syncden.contract.ContractPolicy
import app.syncden.contract.ContractRoutes
import app.syncden.contract.DeleteRemoteFileRequest
import app.syncden.contract.ErrorResponse
import app.syncden.contract.FilesResponse
import app.syncden.contract.FolderMode
import app.syncden.contract.FolderRulesResponse
import app.syncden.contract.FolderWatchStatusesResponse
import app.syncden.contract.IdTokenChallenge
import app.syncden.contract.IdTokenSignIn
import app.syncden.contract.IgnoreListRequest
import app.syncden.contract.LoginResponse
import app.syncden.contract.OkResponse
import app.syncden.contract.PendingDownloadsResponse
import app.syncden.contract.PendingUploadsResponse
import app.syncden.contract.PingResponse
import app.syncden.contract.RecentEventsResponse
import app.syncden.contract.RelayStatusInfo
import app.syncden.contract.RemoteFileStateInfo
import app.syncden.contract.RemoteFilesResponse
import app.syncden.contract.StatsResponse
import app.syncden.contract.SyncActivity
import app.syncden.contract.SyncStats
import app.syncden.contract.TrackedFile
import app.syncden.contract.UpdateFolderRequest
import kotlin.time.Duration
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.SerializationStrategy

/**
 * A route that did not answer with success: [status] is the HTTP status and
 * the message the core's own (`ErrorResponse`), or `null` with no reply
 * within the route's deadline ([ContractPolicy.requestTimeout] unless the
 * route says otherwise).
 */
class IpcException(val status: Int?, message: String) : Exception(message)

/**
 * The IPC routes a desktop client calls over the socket, answered in process
 * by the same handlers. One function per route, typed with the contract.
 *
 * Besides [IpcException], a call throws [CoreException.NotRunning] when no
 * run is active, and UniFFI's [InternalException] when the core panicked
 * answering it.
 */
class IpcClient {
    suspend fun ping(): PingResponse = get(ContractRoutes.ping, PingResponse.serializer())

    suspend fun auth(): AuthStatusInfo = get(ContractRoutes.auth, AuthStatusInfo.serializer())

    suspend fun relay(): RelayStatusInfo = get(ContractRoutes.relay, RelayStatusInfo.serializer())

    /** Start a sign-in: the OAuth client to ask Google for a token, and the nonce it must carry. */
    suspend fun idTokenChallenge(): IdTokenChallenge =
        send("POST", ContractRoutes.authIdTokenChallenge, ByteArray(0), IdTokenChallenge.serializer())

    /**
     * Finish a sign-in with the ID token Google issued for the challenge.
     * Signed in, the answer carries `auth`; an account with no room for this
     * phone answers `device_limit` instead, with nothing kept. Waits the
     * core's own bound on the relay plus a grace, so the core's answer, not
     * this deadline, ends the call.
     */
    suspend fun signInWithIdToken(request: IdTokenSignIn): LoginResponse =
        send(
            "POST",
            ContractRoutes.authIdToken,
            contractJson.encodeToString(IdTokenSignIn.serializer(), request).encodeToByteArray(),
            LoginResponse.serializer(),
            ContractPolicy.idTokenSignInDeadline,
        )

    /** Sign out: the core forgets the account and ends its session on the relay. */
    suspend fun logout() {
        send("POST", ContractRoutes.authLogout, ByteArray(0), OkResponse.serializer())
    }

    /** This device's folders, and the damage that kept the configuration unread. */
    suspend fun config(): ConfigResponse = get(ContractRoutes.config, ConfigResponse.serializer())

    suspend fun folderStatuses(): FolderWatchStatusesResponse =
        get(ContractRoutes.folderStatuses, FolderWatchStatusesResponse.serializer())

    /**
     * Every device on the account, with the folders each syncs: this device
     * first, then the others from the most recently seen. Read from the
     * relay, so offline it fails (502).
     */
    suspend fun accountDevices(): AccountDevicesResponse =
        get(ContractRoutes.accountDevices, AccountDevicesResponse.serializer())

    /**
     * The account's plan, its usage and its limits, read from the relay, so
     * offline it fails (502). Plans are bought and managed on the web
     * dashboard.
     */
    suspend fun billingMe(): BillingMeResponse = get(ContractRoutes.billingMe, BillingMeResponse.serializer())

    /**
     * Add a folder with its own rules (mode, include list and skip list); an
     * invalid pattern refuses the whole add. Without `replace` they join the
     * rules a folder another device syncs already holds; with it they become
     * its whole rules on every device. The list learns of it from
     * `config:changed`.
     */
    suspend fun addFolder(request: AddFolderRequest) {
        post(ContractRoutes.folders, request, AddFolderRequest.serializer(), OkResponse.serializer())
    }

    /**
     * A folder's stored rules, configured here or not: what the add form
     * shows for a folder another device syncs. The core asks the relay
     * first, for a few seconds at most.
     */
    suspend fun folderRules(id: String): FolderRulesResponse =
        get(folderAction(id, ContractRoutes.folderActionRules), FolderRulesResponse.serializer())

    /**
     * Rename a folder: [description] is the name it shows, trimmed by the
     * core; empty shows its id. The list learns of it from `config:changed`.
     */
    suspend fun updateFolder(id: String, description: String) {
        val body = json(UpdateFolderRequest(description), UpdateFolderRequest.serializer())
        send("PATCH", folderById(id), body, OkResponse.serializer())
    }

    /**
     * Make [patterns], in order, the whole of every folder's list. Kept on
     * the device at once and sent to the account's other devices once
     * online. Blank lines may stay in; the core drops them and refuses the
     * whole list, naming the line, when one pattern is invalid.
     */
    suspend fun replaceGlobalIgnore(patterns: List<String>) {
        putIgnore(IgnoreListRequest(patterns = patterns))
    }

    /**
     * Make [mode], [include] and the skip list [patterns], each in order,
     * the whole of [folderId]'s own rules; [include] is kept in either mode.
     * Kept and sent as [replaceGlobalIgnore] is; the core also refuses "Sync
     * only" with no include line naming something.
     */
    suspend fun replaceFolderRules(folderId: String, mode: FolderMode, include: List<String>, patterns: List<String>) {
        putIgnore(IgnoreListRequest(folder_id = folderId, patterns = patterns, mode = mode, include = include))
    }

    /**
     * Stop syncing a folder on this device. Its files stay on disk and nothing
     * is deleted elsewhere; the list learns of it from `config:changed`.
     */
    suspend fun removeFolder(id: String) {
        send("DELETE", folderById(id), ByteArray(0), OkResponse.serializer())
    }

    /**
     * Rescan a folder and pull its remote changes. The core answers once the
     * pass is queued, and a request while one runs adds one pass after it.
     * A paused folder answers 409.
     */
    suspend fun syncFolder(id: String) {
        send("POST", folderAction(id, ContractRoutes.folderActionSync), ByteArray(0), OkResponse.serializer())
    }

    /**
     * Stop syncing a folder until it is resumed: its changes wait on this
     * device. The folder's watch status turns `paused`.
     */
    suspend fun pauseFolder(id: String) {
        send("POST", folderAction(id, ContractRoutes.folderActionPause), ByteArray(0), OkResponse.serializer())
    }

    /** Sync a paused folder again; what waited goes out. */
    suspend fun resumeFolder(id: String) {
        send("POST", folderAction(id, ContractRoutes.folderActionResume), ByteArray(0), OkResponse.serializer())
    }

    /** One folder's files, bytes and last change, from the local index. */
    suspend fun stats(folderId: String): SyncStats =
        get(
            "${ContractRoutes.stats}?${ContractRoutes.queryFolder}=${percentEncode(folderId)}",
            StatsResponse.serializer(),
        ).stats

    /**
     * Whether the core has sync work in hand: busy from the moment a
     * [syncFolder] answers until its pass has ended, idle with nothing left
     * it can do now, stalled while the relay cannot be reached.
     */
    suspend fun syncActivity(): SyncActivity = get(ContractRoutes.syncActivity, SyncActivity.serializer())

    /** Every queued upload, oldest first, with the bus head the rows were read at. */
    suspend fun uploadsPending(): PendingUploadsResponse =
        get(ContractRoutes.uploadsPending, PendingUploadsResponse.serializer())

    /** Every in-flight or retrying download, oldest first, with the bus head the rows were read at. */
    suspend fun downloadsPending(): PendingDownloadsResponse =
        get(ContractRoutes.downloadsPending, PendingDownloadsResponse.serializer())

    /** The newest [limit] rows of the core's activity ring, newest first: [folder]'s, or every folder's with `null`. */
    suspend fun eventsRecent(limit: Long, folder: String?): RecentEventsResponse {
        val query = listOfNotNull(
            "${ContractRoutes.queryLimit}=$limit".takeIf { limit > 0 },
            folder?.takeIf { it.isNotEmpty() }?.let { "${ContractRoutes.queryFolder}=${percentEncode(it)}" },
        )
        val path = if (query.isEmpty()) ContractRoutes.eventsRecent else "${ContractRoutes.eventsRecent}?${query.joinToString("&")}"
        return get(path, RecentEventsResponse.serializer())
    }

    /** Empty the core's activity ring: [folder]'s rows, or every folder's with `null`. */
    suspend fun clearEvents(folder: String?) {
        send("POST", withFolder(ContractRoutes.eventsClear, folder), ByteArray(0), OkResponse.serializer())
    }

    /** The local index's rows, directories included: [folder]'s, or every folder's with `null`. */
    suspend fun files(folder: String?): List<TrackedFile> =
        get(withFolder(ContractRoutes.files, folder), FilesResponse.serializer()).files

    /** What this device has confirmed on the relay: [folder]'s, or every folder's with `null`. */
    suspend fun remoteFiles(folder: String?): List<RemoteFileStateInfo> =
        get(withFolder(ContractRoutes.filesRemote, folder), RemoteFilesResponse.serializer()).states

    /**
     * Delete a file on every device that syncs [folderId]: the core trashes
     * its local copy and announces the delete, so each peer trashes its own.
     * A file the relay-side list does not show answers 404, one already
     * being deleted or in a paused folder 409.
     */
    suspend fun deleteRemoteFile(folderId: String, fileIdentityId: String) {
        val request = DeleteRemoteFileRequest(file_identity_id = fileIdentityId, sync_folder = folderId)
        val body = json(request, DeleteRemoteFileRequest.serializer())
        send("DELETE", ContractRoutes.filesRemote, body, OkResponse.serializer())
    }

    /** Replace an ignore list, or a folder's whole rules. */
    private suspend fun putIgnore(request: IgnoreListRequest) {
        send("PUT", ContractRoutes.configIgnore, json(request, IgnoreListRequest.serializer()), OkResponse.serializer())
    }

    /** `routes::folder_by_id`: the id percent-encoded as one path segment. */
    private fun folderById(id: String): String = "${ContractRoutes.folders}/${percentEncode(id)}"

    /** `routes::folder_action`: one of the `folderAction*` segments after the folder's path. */
    private fun folderAction(id: String, action: String): String = "${folderById(id)}/$action"

    /** `routes::with_folder`: [base] with `?folder=<id>`, or bare for every folder. */
    private fun withFolder(base: String, folder: String?): String =
        if (folder.isNullOrEmpty()) base else "$base?${ContractRoutes.queryFolder}=${percentEncode(folder)}"

    private fun <B> json(body: B, bodyType: SerializationStrategy<B>): ByteArray =
        contractJson.encodeToString(bodyType, body).encodeToByteArray()

    private suspend fun <T> get(path: String, reply: DeserializationStrategy<T>): T =
        send("GET", path, ByteArray(0), reply)

    private suspend fun <B, T> post(
        path: String,
        body: B,
        bodyType: SerializationStrategy<B>,
        reply: DeserializationStrategy<T>,
    ): T = send("POST", path, json(body, bodyType), reply)

    private suspend fun <T> send(
        method: String,
        path: String,
        body: ByteArray,
        reply: DeserializationStrategy<T>,
        deadline: Duration = ContractPolicy.requestTimeout,
    ): T {
        val response = withTimeoutOrNull(deadline) { ipcCall(method, path, body) }
            ?: throw IpcException(null, "$method $path did not answer in time")
        if (response.status !in 200..299) {
            throw IpcException(response.status, errorMessage(response))
        }
        return try {
            contractJson.decodeFromString(reply, response.body.decodeToString())
        } catch (e: IllegalArgumentException) {
            throw IpcException(response.status, "$method $path answered with a reply this build cannot read")
        }
    }

    /**
     * Every UTF-8 byte outside RFC 3986's unreserved set as `%XX`, as the
     * crate's `urlencoding::encode` does.
     */
    private fun percentEncode(raw: String): String =
        buildString {
            for (byte in raw.encodeToByteArray()) {
                val value = byte.toInt() and 0xFF
                val char = value.toChar()
                if (char in 'A'..'Z' || char in 'a'..'z' || char in '0'..'9' || char in UNRESERVED_MARKS) {
                    append(char)
                } else {
                    append('%').append(HEX_DIGITS[value shr 4]).append(HEX_DIGITS[value and 0xF])
                }
            }
        }

    private fun errorMessage(response: IpcResponse): String =
        try {
            contractJson.decodeFromString(ErrorResponse.serializer(), response.body.decodeToString()).error
        } catch (e: IllegalArgumentException) {
            "HTTP ${response.status}"
        }

    private companion object {
        /** RFC 3986's unreserved characters besides ASCII letters and digits. */
        const val UNRESERVED_MARKS = "-._~"

        const val HEX_DIGITS = "0123456789ABCDEF"
    }
}
