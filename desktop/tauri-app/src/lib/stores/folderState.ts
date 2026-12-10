import { ContractCopy } from '@syncden/ui/contract/copy'
import { watchStatusLabel } from '../config/statusConfig'
import { fillCopy } from '@syncden/ui/utils/format'
import { queueStore } from './queue.svelte'
import { relayStore } from './relay.svelte'
import { watchStatusStore } from './watchStatus.svelte'
import type { IconName } from '@syncden/ui/components/icons'

/**
 * A folder's state as its Home row says it: a small mark and a few words.
 * Judged in the order of `folderMark`; the counts are the folder's listed
 * queue rows.
 * - `syncing`: rows moving or waiting their turn.
 * - `waiting`: offline with rows waiting.
 * - `failed`: rows the sync service keeps retrying.
 * - `tooLarge`: uploads too large for the plan, parked until they fit.
 * - `missing`: the folder's location is gone.
 * - `unavailable`: nothing watches the folder, for another reason.
 * - `stopped`: the relay refused this device, so every folder stops.
 * - `offline`: offline with nothing waiting, so not known to be up to date.
 * - `connecting`: reaching the relay; the last known state no longer counts.
 * - `disconnected`: not connected and not trying.
 * - `limited`: watched with periodic scans (`degraded`) or on demand
 *   (`unarmed`).
 */
export type FolderMark =
  | { kind: 'upToDate' }
  | { kind: 'syncing'; files: number }
  | { kind: 'waiting'; changes: number }
  | { kind: 'failed'; files: number }
  | { kind: 'tooLarge'; files: number }
  | { kind: 'paused' }
  | { kind: 'missing' }
  | { kind: 'unavailable' }
  | { kind: 'stopped' }
  | { kind: 'offline' }
  | { kind: 'connecting' }
  | { kind: 'disconnected' }
  | { kind: 'limited'; status: string }

export function folderMarkWords(mark: FolderMark): string {
  switch (mark.kind) {
    case 'upToDate':
      return ContractCopy.statusUpToDate
    case 'syncing':
      return mark.files === 1
        ? ContractCopy.statusSyncingFile
        : fillCopy(ContractCopy.statusSyncingFiles, { count: mark.files })
    case 'waiting':
      return mark.changes === 1
        ? ContractCopy.homeChangeWaiting
        : fillCopy(ContractCopy.homeChangesWaiting, { count: mark.changes })
    case 'failed':
      return mark.files === 1
        ? ContractCopy.statusFileFailed
        : fillCopy(ContractCopy.statusFilesFailed, { count: mark.files })
    case 'tooLarge':
      return mark.files === 1
        ? ContractCopy.statusFileTooLarge
        : fillCopy(ContractCopy.statusFilesTooLarge, { count: mark.files })
    case 'paused':
      return ContractCopy.watchBadgePaused
    case 'missing':
      return ContractCopy.foldersMissing
    case 'unavailable':
      return ContractCopy.watchBadgeError
    case 'stopped':
      return ContractCopy.foldersStopped
    case 'offline':
      return ContractCopy.relayOfflinePillOther
    case 'connecting':
      return ContractCopy.relayPillConnecting
    case 'disconnected':
      return ContractCopy.relayPillDisconnected
    case 'limited':
      return watchStatusLabel(mark.status) ?? ContractCopy.watchBadgeDegraded
  }
}

export function folderMarkIcon(mark: FolderMark): IconName {
  switch (mark.kind) {
    case 'upToDate':
      return 'check'
    case 'syncing':
      return 'sync'
    case 'waiting':
      return 'history'
    case 'failed':
    case 'tooLarge':
    case 'missing':
    case 'unavailable':
      return 'alert'
    case 'paused':
      return 'pause'
    case 'stopped':
      return 'forbid'
    case 'offline':
    case 'connecting':
    case 'disconnected':
      return 'cloud'
    case 'limited':
      return 'info'
  }
}

/** The mark's colour, as a CSS value. */
export function folderMarkColor(mark: FolderMark): string {
  switch (mark.kind) {
    case 'upToDate':
      return 'var(--status-success)'
    case 'syncing':
      return 'var(--accent-primary)'
    case 'waiting':
    case 'tooLarge':
    case 'paused':
    case 'limited':
      return 'var(--status-warning)'
    case 'failed':
    case 'missing':
    case 'unavailable':
      return 'var(--status-error)'
    case 'stopped':
    case 'offline':
    case 'connecting':
    case 'disconnected':
      return 'var(--text-muted)'
  }
}

/**
 * The words' colour: a state that wants a look reads in the mark's colour,
 * a healthy or greyed-out one stays muted.
 */
export function folderMarkWordsColor(mark: FolderMark): string {
  switch (mark.kind) {
    case 'upToDate':
    case 'stopped':
    case 'offline':
    case 'connecting':
    case 'disconnected':
      return 'var(--text-muted)'
    case 'syncing':
    case 'waiting':
    case 'failed':
    case 'tooLarge':
    case 'paused':
    case 'missing':
    case 'unavailable':
    case 'limited':
      return folderMarkColor(mark)
  }
}

/** Reaching the relay greys the folder's name out until it is back. */
export function folderMarkDimsName(mark: FolderMark): boolean {
  return mark.kind === 'connecting'
}

/**
 * A folder's state: its watch status, then a relay refusal, retrying rows,
 * too-large rows, the connection, moving rows, and last a watch that only scans.
 * Reads `$state`, so a template or `$derived` that calls it stays current.
 */
export function folderMark(folderId: string): FolderMark {
  const watch = watchStatusStore.statuses[folderId]
  switch (watch?.status) {
    case 'paused':
      return { kind: 'paused' }
    case 'error':
      return watch.reason === 'root missing' ? { kind: 'missing' } : { kind: 'unavailable' }
  }
  const connection = relayStore.status?.status
  if (connection === 'error') return { kind: 'stopped' }
  const rows = queueStore.rows(folderId)
  if (rows.retrying > 0) return { kind: 'failed', files: rows.retrying }
  if (rows.tooLarge > 0) return { kind: 'tooLarge', files: rows.tooLarge }
  switch (connection) {
    case 'connected':
      break
    case 'connecting':
      return { kind: 'connecting' }
    case 'offline':
      return rows.total > 0 ? { kind: 'waiting', changes: rows.total } : { kind: 'offline' }
    default:
      return { kind: 'disconnected' }
  }
  if (rows.moving > 0) return { kind: 'syncing', files: rows.moving }
  if (watch?.status === 'degraded' || watch?.status === 'unarmed') return { kind: 'limited', status: watch.status }
  return { kind: 'upToDate' }
}
