import { client, userDetail } from '../api/client'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { ContractPolicy } from '@syncden/ui/contract/policy'
import { isFileEventInfo } from '../api/shape'
import { logError, logWarn } from '../log'
import { timeOf } from '../utils/changeGrouping'
import { fillCopy } from '@syncden/ui/utils/format'
import { navStore } from './nav.svelte'
import { ReloadChain } from './reloadChain'
import type { FileEventInfo } from '@syncden/ui/contract/types'

/**
 * One list of Activity rows, newest first, for every folder or one. A read
 * fetches the newest `activityRingCap` rows; the owning store feeds in live
 * `file:event`s, and a read keeps live rows the daemon has not saved yet.
 */
export class EventFeed {
  /** The folder read; null for every folder. */
  folder = $state<string | null>(null)
  events = $state.raw<FileEventInfo[]>([])
  /** Whether a read of the current folder has landed. */
  loaded = $state(false)
  loading = $state(false)
  /** The current folder has never loaded and its last read failed. */
  failed = $state(false)
  /** The live rows that arrived while a read was out, oldest first. */
  #arrivals: FileEventInfo[] | null = null
  /** Moves on every folder switch and every Clear, so a read sent before
   *  either never lands over it. */
  #epoch = 0
  readonly #chain = new ReloadChain((silent) => this.#fetch(silent))

  /** Reads `folder` from now on. Another folder's rows leave at once; the
   *  same folder's stay while a quiet read brings them up to date. */
  async show(folder: string | null) {
    if (folder !== this.folder) {
      this.folder = folder
      this.events = []
      this.loaded = false
      this.failed = false
      this.#epoch += 1
    }
    await this.#load(this.loaded)
  }

  /** A quiet re-read, for a resync and for Resume. */
  reload() {
    void this.#load(true)
  }

  /** The failed card's Retry. */
  retry() {
    return this.#load(false)
  }

  /** Whether `event` is one of the feed's folder's. */
  matches(event: FileEventInfo): boolean {
    return this.folder === null || event.sync_folder === this.folder
  }

  /** A live row, in front of the list when it belongs to the feed's folder. */
  receive(event: FileEventInfo) {
    if (!this.matches(event) || this.events.some((e) => e.event_id === event.event_id)) return
    this.#arrivals?.push(event)
    this.events = [event, ...this.events].slice(0, ContractPolicy.activityRingCap)
  }

  /** A Clear landed: nothing is left to show, and a read already out holds
   *  rows the daemon no longer has. The feed counts as read: the daemon
   *  holds nothing for it now. */
  empty() {
    this.events = []
    if (this.#arrivals) this.#arrivals = []
    this.#epoch += 1
    this.loaded = true
    this.failed = false
  }

  async #load(silent: boolean) {
    if (!silent) this.loading = true
    await this.#chain.request(silent)
    if (!silent) this.loading = false
  }

  async #fetch(_silent: boolean) {
    const folder = this.folder
    const epoch = this.#epoch
    this.#arrivals = []
    try {
      const rows = await client.getRecentEvents(ContractPolicy.activityRingCap, folder)
      if (epoch !== this.#epoch) return
      const merged = [...this.#unsaved(rows), ...rows].slice(0, ContractPolicy.activityRingCap)
      // Diff-guarded: an unchanged read leaves the list, and every unfolded
      // group, alone.
      if (!sameEvents(merged, this.events)) this.events = merged
      this.loaded = true
      this.failed = false
    } catch (err) {
      logWarn(`activity.refresh ${folder ?? 'all'}`, err)
      if (epoch === this.#epoch && !this.loaded) this.failed = true
    } finally {
      this.#arrivals = null
    }
  }

  /** The listed rows a read does not hold that are still live: the daemon
   *  publishes a local change before saving it, so a read can miss rows
   *  already on screen. Those that arrived during the read stay, and so do
   *  those newer than the read's newest; older ones left the ring. */
  #unsaved(rows: FileEventInfo[]): FileEventInfo[] {
    const read = new Set(rows.map((row) => row.event_id))
    const arrived = new Set((this.#arrivals ?? []).map((event) => event.event_id))
    const cutoff = rows.length > 0 ? timeOf(rows[0]) : null
    return this.events.filter(
      (event) =>
        !read.has(event.event_id) && (arrived.has(event.event_id) || (cutoff !== null && timeOf(event) >= cutoff)),
    )
  }
}

function sameEvents(a: FileEventInfo[], b: FileEventInfo[]): boolean {
  return a.length === b.length && a.every((event, i) => event.event_id === b[i].event_id)
}

/**
 * The Activity page's feed, filtered to one folder or none. Pause freezes the
 * list and only counts arrivals (`pendingCount`); Resume re-reads it. Clear
 * empties the filtered folder's rows, or every folder's.
 */
class ActivityStore {
  readonly feed = new EventFeed()
  paused = $state(false)
  /** Changes that arrived while paused; the paused line's "N new", reset on
   *  Resume and by a filter change. */
  pendingCount = $state(0)
  clearing = $state(false)
  /** A refused Clear, under the header, until the next Clear or filter. */
  clearError = $state<string | null>(null)

  /** The folder the page is filtered to; null for every folder. */
  get folder() {
    return this.feed.folder
  }

  prime() {
    return this.feed.show(null)
  }

  listen() {
    client.subscribe('file:event', (evt: unknown) => {
      const event = isFileEventInfo(evt) ? evt : null
      if (!event) logWarn('activity.file:event payload shape', evt)
      if (this.paused) {
        // An unreadable row can't be filtered, so it counts.
        if (!event || this.feed.matches(event)) this.pendingCount += 1
        return
      }
      // A payload this build cannot read: re-read the ring instead.
      if (!event) {
        this.feed.reload()
        return
      }
      this.feed.receive(event)
    })
    // A dropped or missed live stream heals from the durable ring. While
    // paused the list stays frozen; Resume re-reads anyway.
    client.subscribe('stream:resync', () => {
      if (!this.paused) this.feed.reload()
    })
  }

  /** The folder filter: every folder (null) or one. A paused page stays
   *  paused, on the new folder's rows. */
  show(folder: string | null) {
    if (folder === this.feed.folder) return
    this.pendingCount = 0
    this.clearError = null
    void this.feed.show(folder)
  }

  /** A filter on a folder the config no longer lists falls back to every
   *  folder. */
  forgetFolders(except: ReadonlySet<string>) {
    const folder = this.feed.folder
    if (folder !== null && !except.has(folder)) this.show(null)
  }

  togglePaused() {
    if (this.paused) {
      this.paused = false
      this.pendingCount = 0
      this.feed.reload()
    } else {
      this.paused = true
    }
  }

  /** Empties what the filter shows. A refusal keeps the list and says why
   *  under the header. Allowed while paused. */
  async clear() {
    if (this.clearing) return
    this.clearing = true
    this.clearError = null
    const folder = this.feed.folder
    try {
      await client.clearEvents(folder)
      // The filter moved during the round trip: the new folder's read may
      // predate the Clear.
      if (folder !== this.feed.folder) {
        this.feed.reload()
        return
      }
      this.feed.empty()
      this.pendingCount = 0
    } catch (err) {
      logError(`activity.clear ${folder ?? 'all'}`, err)
      if (folder === this.feed.folder) {
        this.clearError = fillCopy(ContractCopy.activityClearFailed, { detail: userDetail(err) })
      }
    } finally {
      this.clearing = false
    }
  }
}

export const activityStore = new ActivityStore()

/**
 * The open folder page's Changes tab: that folder's feed, read when the tab
 * opens and kept current while it shows. It never pauses.
 */
class ChangesStore {
  readonly feed = new EventFeed()
  /** The folder whose Changes tab shows; null while none does. */
  folderId = $state<string | null>(null)

  listen() {
    client.subscribe('file:event', (evt: unknown) => {
      if (this.folderId === null) return
      if (!isFileEventInfo(evt)) {
        this.feed.reload()
        return
      }
      this.feed.receive(evt)
    })
    client.subscribe('stream:resync', () => {
      if (this.folderId !== null) this.feed.reload()
    })
  }

  /** The tab appeared for `folderId`. */
  open(folderId: string) {
    this.folderId = folderId
    return this.feed.show(folderId)
  }

  /** The tab went away. A tab of another folder that opened since keeps the
   *  store. */
  close(folderId: string) {
    if (this.folderId === folderId) this.folderId = null
  }
}

export const changesStore = new ChangesStore()

/** The Activity page, filtered to `folder` (every folder for null): a
 *  folder's "See all in Activity". */
export function showActivity(folder: string | null) {
  activityStore.show(folder)
  navStore.go('activity')
}
