import { client, type EventFrame } from '../api/client'
import { isPendingDownload, isPendingUpload, isQueueStats } from '../api/shape'
import { logWarn } from '../log'
import { ReloadChain } from './reloadChain'
import { FailReason, FileStatus, type FileEventType, type PendingDownload, type PendingUpload } from '@syncden/ui/contract/types'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { fillCopy } from '@syncden/ui/utils/format'

// The identity of a queue row in either direction: `folder_id` and
// `file_identity_id`.
type QueueRow = Pick<PendingUpload, 'folder_id' | 'file_identity_id'>

function matches(a: QueueRow, b: QueueRow) {
  return a.file_identity_id === b.file_identity_id && a.folder_id === b.folder_id
}

// Moves one row for a live event: an exit takes it off the list, any other
// kind updates it in place or appends it (the snapshot's oldest-first order).
function moved<T extends QueueRow>(rows: T[], next: T, exit: boolean): T[] {
  if (exit) return rows.filter((row) => !matches(row, next))
  const idx = rows.findIndex((row) => matches(row, next))
  if (idx < 0) return [...rows, next]
  const copy = rows.slice()
  copy[idx] = next
  return copy
}

// A live event of one list: whether its kind takes the row off the list
// (`completed`, `removed`), and its frame.
interface QueueEvent {
  exit: boolean
  frame: EventFrame
}

// Orders one queue list's live events against its snapshot by the daemon's
// bus id: an event at or below the snapshot's `head_id` is already in the
// rows. Events that arrive while a snapshot is in flight are held until it lands.
class SnapshotOrder {
  #head = 0
  #held: QueueEvent[] | null = null

  // Whether `event` applies now: false when a snapshot in flight holds it,
  // or when the current snapshot already covers it.
  admit(event: QueueEvent): boolean {
    if (this.#held) {
      this.#held.push(event)
      return false
    }
    return !this.#covers(event)
  }

  // Start holding events: called before the snapshot request is sent.
  beginSnapshot() {
    this.#held = []
  }

  // A snapshot that never arrived: stop holding, keep the current head, and
  // hand back the held events it does not cover.
  abandonSnapshot(): QueueEvent[] {
    return this.endSnapshot(this.#head)
  }

  // Seat the snapshot's head and hand back, in arrival order, the held
  // events it does not cover.
  endSnapshot(head: number): QueueEvent[] {
    this.#head = head
    const pending = (this.#held ?? []).filter((event) => !this.#covers(event))
    this.#held = null
    return pending
  }

  #covers({ frame }: QueueEvent): boolean {
    return frame.id !== null && frame.id <= this.#head
  }
}

// The Sync details subtitle's counts, folded from the listed rows of both
// directions. Each row lands in the bucket its pill names (`queuePillFor`).
export interface QueueCounts {
  uploading: number
  pending: number
  downloading: number
  retrying: number
  tooLarge: number
}

// An upload over the plan's per-file limit. The daemon parks it rather than
// retrying it: it waits until the limit allows it or the file changes, so it
// counts apart from the retrying rows. Files tab rows read it too.
export function isTooLarge(status: FileStatus, reason: FailReason | undefined): boolean {
  return status === FileStatus.ErrorUpload && reason === FailReason.FileTooLarge
}

// The bucket a row counts in. Exhaustive: a new status is a type error
// here, as it is in `queuePillFor`.
function bucketOf(status: FileStatus, reason: FailReason | undefined): keyof QueueCounts {
  switch (status) {
    case FileStatus.Uploading:
      return 'uploading'
    case FileStatus.Downloading:
      return 'downloading'
    case FileStatus.ErrorUpload:
    case FileStatus.ErrorDownload:
      return isTooLarge(status, reason) ? 'tooLarge' : 'retrying'
    case FileStatus.Pending:
    case FileStatus.PendingDelete:
    case FileStatus.Synced:
    case FileStatus.ErrorSave:
    case FileStatus.Ignored:
      return 'pending'
  }
}

// One folder's listed rows, both directions: moving or waiting, retrying
// (`storageFull` of them refused for the account's storage), and too large.
export interface FolderQueue {
  moving: number
  retrying: number
  storageFull: number
  tooLarge: number
  total: number
}

const NO_ROWS: FolderQueue = { moving: 0, retrying: 0, storageFull: 0, tooLarge: 0, total: 0 }

// A queue row the sync service keeps retrying on its own. A too-large row is
// parked, not retrying.
export function isRetrying(status: FileStatus, reason: FailReason | undefined): boolean {
  return bucketOf(status, reason) === 'retrying'
}

// One listed row of either queue, as Sync details lists it.
export interface QueueEntry {
  // The direction and the row's key: an upload and a download of one file
  // are two rows.
  id: string
  folderId: string
  path: string
  // This device sends the change (a create, an edit, a delete or a rename),
  // or fetches the file.
  direction: { kind: 'upload'; event: FileEventType } | { kind: 'download' }
  // Unknown for a download until it lands.
  size: number | null
  status: FileStatus
  // Why a row in error failed, when the daemon recorded it.
  failReason?: FailReason
}

// Both directions of the daemon's work queue, each a snapshot plus live
// events. Every count shown is folded from the listed rows; the
// `queue:stats-changed` push only tells the store when a list needs re-pulling.
class QueueStore {
  items = $state.raw<PendingUpload[]>([])
  downloads = $state.raw<PendingDownload[]>([])

  // The subtitle's buckets over every listed row.
  counts = $derived.by((): QueueCounts => {
    const counts: QueueCounts = { uploading: 0, pending: 0, downloading: 0, retrying: 0, tooLarge: 0 }
    for (const row of [...this.items, ...this.downloads]) counts[bucketOf(row.status, row.fail_reason)] += 1
    return counts
  })

  // Every listed row, both directions: the header pill and the status line's
  // "Syncing N files".
  get totalQueued() { return this.items.length + this.downloads.length }

  // The listed rows grouped by their pill, in a fixed order, a group with no
  // rows left out: "2 uploading · 5 pending". The parts always add up to
  // `totalQueued`, since both count the same rows.
  summary = $derived.by((): string => {
    if (this.totalQueued === 0) return ContractCopy.queueEmpty
    const { uploading, pending, downloading, retrying, tooLarge } = this.counts
    const parts: [string, number][] = [
      [ContractCopy.queueUploading, uploading],
      [ContractCopy.queuePending, pending],
      [ContractCopy.queueDownloading, downloading],
      [ContractCopy.queueRetrying, retrying],
      [ContractCopy.queueTooLarge, tooLarge],
    ]
    return parts
      .filter(([, count]) => count > 0)
      .map(([template, count]) => fillCopy(template, { count }))
      .join(' · ')
  })

  // The listed rows per folder, both directions, in one fold over the lists.
  byFolder = $derived.by((): Record<string, FolderQueue> => {
    const folded: Record<string, FolderQueue> = {}
    for (const row of [...this.items, ...this.downloads]) {
      const folder = (folded[row.folder_id] ??= { ...NO_ROWS })
      switch (bucketOf(row.status, row.fail_reason)) {
        case 'retrying':
          folder.retrying += 1
          if (row.fail_reason === FailReason.StorageFull) folder.storageFull += 1
          break
        case 'tooLarge':
          folder.tooLarge += 1
          break
        default:
          folder.moving += 1
      }
      folder.total += 1
    }
    return folded
  })

  // Every listed row, the uploads then the downloads, each in the daemon's
  // order (oldest first).
  entries = $derived.by((): QueueEntry[] => [
    ...this.items.map((row) => ({
      id: `up:${row.folder_id}:${row.file_identity_id}`,
      folderId: row.folder_id,
      path: row.file_path,
      direction: { kind: 'upload' as const, event: row.event_type },
      size: row.file_size,
      status: row.status,
      failReason: row.fail_reason,
    })),
    ...this.downloads.map((row) => ({
      id: `down:${row.folder_id}:${row.file_identity_id}`,
      folderId: row.folder_id,
      path: row.file_path,
      direction: { kind: 'download' as const },
      size: row.file_size ?? null,
      status: row.status,
      failReason: row.fail_reason,
    })),
  ])

  // The retrying uploads the account's storage refused, every folder's.
  storageFull = $derived.by((): number =>
    Object.values(this.byFolder).reduce((sum, folder) => sum + folder.storageFull, 0),
  )

  // A folder's listed rows; none when the lists hold none of it.
  rows(folderId: string): FolderQueue {
    return this.byFolder[folderId] ?? NO_ROWS
  }

  readonly #uploadsOrder = new SnapshotOrder()
  readonly #downloadsOrder = new SnapshotOrder()

  // Each half re-pulls through its own chain, so overlapping re-pulls never
  // land out of order.
  readonly #uploads = new ReloadChain(() => this.#fetchUploads())
  readonly #downloads = new ReloadChain(() => this.#fetchDownloads())

  // Re-pull the authoritative snapshots of both queues.
  async refresh(): Promise<void> {
    await Promise.all([this.refreshUploads(), this.refreshDownloads()])
  }

  refreshUploads(): Promise<void> {
    return this.#uploads.request(true)
  }

  refreshDownloads(): Promise<void> {
    return this.#downloads.request(true)
  }

  // A rejected fetch releases the held events to the live list.
  async #fetchUploads(): Promise<void> {
    this.#uploadsOrder.beginSnapshot()
    let snapshot
    try {
      snapshot = await client.getPendingUploads()
    } catch (err) {
      for (const event of this.#uploadsOrder.abandonSnapshot()) this.#applyUpload(event)
      throw err
    }
    this.items = snapshot.uploads
    for (const event of this.#uploadsOrder.endSnapshot(snapshot.head_id)) this.#applyUpload(event)
  }

  async #fetchDownloads(): Promise<void> {
    this.#downloadsOrder.beginSnapshot()
    let snapshot
    try {
      snapshot = await client.getPendingDownloads()
    } catch (err) {
      for (const event of this.#downloadsOrder.abandonSnapshot()) this.#applyDownload(event)
      throw err
    }
    this.downloads = snapshot.downloads
    for (const event of this.#downloadsOrder.endSnapshot(snapshot.head_id)) this.#applyDownload(event)
  }

  #receiveUpload(event: QueueEvent) {
    if (this.#uploadsOrder.admit(event)) this.#applyUpload(event)
  }

  #receiveDownload(event: QueueEvent) {
    if (this.#downloadsOrder.admit(event)) this.#applyDownload(event)
  }

  // A payload without the contract's required fields is logged and that list
  // re-pulled.
  #applyUpload({ exit, frame }: QueueEvent) {
    if (isPendingUpload(frame.payload)) {
      this.items = moved(this.items, frame.payload, exit)
    } else {
      logWarn('queue upload event payload shape', frame.payload)
      void this.refreshUploads()
    }
  }

  #applyDownload({ exit, frame }: QueueEvent) {
    if (isPendingDownload(frame.payload)) {
      this.downloads = moved(this.downloads, frame.payload, exit)
    } else {
      logWarn('queue download event payload shape', frame.payload)
      void this.refreshDownloads()
    }
  }

  prime() {
    return this.refresh()
  }

  listen() {
    client.subscribe('queue:stats-changed', (s: unknown) => {
      if (!isQueueStats(s)) {
        logWarn('queue.queue:stats-changed payload shape', s)
        void this.refresh()
        return
      }
      // A safety net: a depth that disagrees with the listed rows re-pulls
      // that list. The push's buckets are never shown.
      if (s.uploads.total !== this.items.length) void this.refreshUploads()
      if (s.downloads.total !== this.downloads.length) void this.refreshDownloads()
    })
    // The daemon reports every change to a listed row, in commit order:
    // `queued`, `started` and `failed` carry the row's new status,
    // `completed` and `removed` take it off the list.
    for (const event of ['upload:queued', 'upload:started', 'upload:failed'] as const) {
      client.subscribeFrames(event, (frame) => this.#receiveUpload({ exit: false, frame }))
    }
    for (const event of ['upload:completed', 'upload:removed'] as const) {
      client.subscribeFrames(event, (frame) => this.#receiveUpload({ exit: true, frame }))
    }
    for (const event of ['download:started', 'download:failed'] as const) {
      client.subscribeFrames(event, (frame) => this.#receiveDownload({ exit: false, frame }))
    }
    for (const event of ['download:completed', 'download:removed'] as const) {
      client.subscribeFrames(event, (frame) => this.#receiveDownload({ exit: true, frame }))
    }
    // A dropped queue event would leave the list stale; re-pull the
    // authoritative snapshots on resync.
    client.subscribe('stream:resync', () => void this.refresh())
  }
}

export const queueStore = new QueueStore()
