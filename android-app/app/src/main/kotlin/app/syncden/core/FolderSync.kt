package app.syncden.core

import android.util.Log

/**
 * Ask every folder of a running core for a pass: a rescan and a pull of its
 * remote changes. Each request answers once its pass is queued, so the core
 * reads busy from then on until the passes have ended. A paused folder
 * answers 409 and is skipped; any other failure is logged under [tag], and
 * that folder syncs on the next occasion.
 */
suspend fun syncEveryFolder(core: CoreHost, tag: String) {
    val folders =
        try {
            core.ipc.config().folders
        } catch (e: IpcException) {
            return notSynced(tag, "folder list", e)
        } catch (e: CoreException) {
            return notSynced(tag, "folder list", e)
        } catch (e: InternalException) {
            return notSynced(tag, "folder list", e)
        }
    Log.i(tag, "syncing ${folders.size} folder(s)")
    for (folder in folders) {
        try {
            core.ipc.syncFolder(folder.id)
        } catch (e: IpcException) {
            if (e.status == HTTP_CONFLICT) {
                Log.i(tag, "folder ${folder.id} is paused; not synced")
            } else {
                notSynced(tag, folder.id, e)
            }
        } catch (e: CoreException) {
            notSynced(tag, folder.id, e)
        } catch (e: InternalException) {
            notSynced(tag, folder.id, e)
        }
    }
}

private fun notSynced(tag: String, what: String, e: Exception) {
    Log.w(tag, "sync of $what failed: ${e.message}")
}

/** A paused folder: quiet by request, not a failure. */
private const val HTTP_CONFLICT = 409
