import { client } from '../api/client'
import { isFolderWatchStatus } from '../api/shape'
import { logWarn } from '../log'
import type { FolderWatchStatus } from '@syncden/ui/contract/types'

class WatchStatusStore {
  // Each folder's last reported watch status, `reason` included. Absent until
  // the folder's status has been received.
  statuses = $state<Record<string, FolderWatchStatus>>({})

  async refresh() {
    try {
      const list = await client.getAllFolderWatchStatuses()
      const map: Record<string, FolderWatchStatus> = {}
      for (const s of list) map[s.folder_id] = s
      this.statuses = map
    } catch (err) {
      logWarn('watchStatus.refresh', err)
    }
  }

  prime() {
    return this.refresh()
  }

  listen() {
    client.subscribe('config:changed', () => this.refresh())
    // A payload this build cannot read is logged and the whole map re-pulled.
    client.subscribe('folder:watch-status-changed', (evt: unknown) => {
      if (isFolderWatchStatus(evt)) {
        this.statuses = { ...this.statuses, [evt.folder_id]: evt }
      } else {
        logWarn('watchStatus.folder:watch-status-changed payload shape', evt)
        void this.refresh()
      }
    })
    client.subscribe('stream:resync', () => this.refresh())
  }
}

export const watchStatusStore = new WatchStatusStore()
