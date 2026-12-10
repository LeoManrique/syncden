import { client } from '../api/client'
import { isFileEventInfo, payloadFolderId } from '../api/shape'
import { logWarn } from '../log'
import { ReloadChain } from './reloadChain'
import { configStore } from './config.svelte'
import { shallowEqual } from '@syncden/ui/utils/equality'
import type { SyncStats } from '@syncden/ui/contract/types'

// Every folder's files and bytes together.
export interface SummaryTotals {
  files: number
  size: number
}

// Files, bytes and the last change of each folder Home lists, and their sums
// for the status card's facts line. A folder is re-read on its own events,
// every folder on a config change or resync. A failed read keeps the last summary.
class SummaryStore {
  // Each configured folder's summary, once its first read landed.
  byFolder = $state.raw<Record<string, SyncStats>>({})

  // Every folder's files and bytes together, once each folder has its
  // summary; until then the facts line counts the folders alone, never a
  // part of the total.
  totals = $derived.by((): SummaryTotals | null => {
    const ids = configStore.folders.map((folder) => folder.id)
    const summaries = ids.map((id) => this.byFolder[id]).filter((stats) => stats !== undefined)
    if (summaries.length !== ids.length) return null
    return {
      files: summaries.reduce((sum, stats) => sum + stats.total_files, 0),
      size: summaries.reduce((sum, stats) => sum + stats.total_size, 0),
    }
  })

  // The folders waiting for a re-read; the chain's next run takes them.
  #stale = new Set<string>()

  // Through the chain: a burst of events is one round trip per folder plus
  // one trailing run.
  readonly #chain = new ReloadChain(() => this.#fetch())

  async #fetch(): Promise<void> {
    const configured = new Set(configStore.folders.map((folder) => folder.id))
    const ids = [...this.#stale].filter((id) => configured.has(id))
    this.#stale.clear()
    const results = await Promise.all(
      ids.map(async (id): Promise<[string, SyncStats | null]> => {
        try {
          return [id, await client.getSyncStats(id)]
        } catch (err) {
          logWarn(`summary.refresh ${id}`, err)
          return [id, null]
        }
      }),
    )
    // Read again after the round trip: a folder removed meanwhile goes, and
    // its summary with it.
    const current = new Set(configStore.folders.map((folder) => folder.id))
    const next: Record<string, SyncStats> = {}
    for (const [id, stats] of Object.entries(this.byFolder)) if (current.has(id)) next[id] = stats
    for (const [id, stats] of results) {
      if (stats && current.has(id) && !shallowEqual(next[id], stats)) next[id] = stats
    }
    if (!shallowEqual(this.byFolder, next)) this.byFolder = next
  }

  #reload(ids: string[]) {
    for (const id of ids) this.#stale.add(id)
    void this.#chain.request(true)
  }

  #reloadAll() {
    this.#reload(configStore.folders.map((folder) => folder.id))
  }

  listen() {
    // A decode miss can't be folder-filtered, so every folder is re-read.
    client.subscribe('file:event', (event: unknown) => {
      if (isFileEventInfo(event)) this.#reload([event.sync_folder])
      else this.#reloadAll()
    })
    const folderEvents = [
      'upload:completed',
      'upload:removed',
      'download:completed',
      'download:removed',
      'folder:watch-status-changed',
    ] as const
    for (const name of folderEvents) {
      client.subscribe(name, (payload: unknown) => {
        const folderId = payloadFolderId(payload)
        if (folderId !== null) this.#reload([folderId])
        else this.#reloadAll()
      })
    }
    client.subscribe('stream:resync', () => this.#reloadAll())
    configStore.onChange(() => this.#reloadAll())
  }

  prime() {
    this.#reloadAll()
  }
}

export const summaryStore = new SummaryStore()
