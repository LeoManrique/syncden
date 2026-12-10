import type { IconName } from '@syncden/ui/components/icons'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { ConfigDamageReason, FailReason, FileEventType, FileStatus, type RelayStatusInfo, type TrackedFile } from '@syncden/ui/contract/types'
import type { StatusTone } from '@syncden/ui/components/tone'
import { isTooLarge } from '../stores/queue.svelte'
import { fillCopy, formatSize } from '@syncden/ui/utils/format'

// Every label and sentence here is the generated `ContractCopy`'s, the text
// all clients share. The colours, the icons and the exhaustive maps are this
// client's own.

export interface StatusStyle {
  label: string
  color: string
  bgColor: string
  icon: IconName
}

// Verbs for the Activity page (past tense). Exhaustive over the contract's
// `FileEventType`, so a new daemon type is a type error here.
export const activityEventStyles: Record<FileEventType, StatusStyle> = {
  [FileEventType.Created]: { label: ContractCopy.activityCreated, color: 'var(--status-success)', bgColor: 'var(--status-success-bg)', icon: 'created' },
  [FileEventType.Modified]: { label: ContractCopy.activityModified, color: 'var(--status-warning)', bgColor: 'var(--status-warning-bg)', icon: 'modified' },
  [FileEventType.Deleted]: { label: ContractCopy.activityDeleted, color: 'var(--status-error)', bgColor: 'var(--status-error-bg)', icon: 'deleted' },
  [FileEventType.Renamed]: { label: ContractCopy.activityRenamed, color: 'var(--status-info)', bgColor: 'var(--status-info-bg)', icon: 'renamed' },
}

// Imperatives for Sync details (verb form). Exhaustive, as above.
export const queueEventStyles: Record<FileEventType, StatusStyle> = {
  [FileEventType.Created]: { label: ContractCopy.queueVerbCreated, color: 'var(--status-success)', bgColor: 'var(--status-success-bg)', icon: 'created' },
  [FileEventType.Modified]: { label: ContractCopy.queueVerbModified, color: 'var(--status-warning)', bgColor: 'var(--status-warning-bg)', icon: 'modified' },
  [FileEventType.Deleted]: { label: ContractCopy.queueVerbDeleted, color: 'var(--status-error)', bgColor: 'var(--status-error-bg)', icon: 'deleted' },
  [FileEventType.Renamed]: { label: ContractCopy.queueVerbRenamed, color: 'var(--status-info)', bgColor: 'var(--status-info-bg)', icon: 'renamed' },
}

// The Sync details page's download row has no verb, so one fixed style stands
// where `queueEventStyles[event_type]` does for an upload row.
export const downloadRowStyle: StatusStyle = {
  label: ContractCopy.queueDownload,
  color: 'var(--status-purple)',
  bgColor: 'var(--status-purple-bg)',
  icon: 'download',
}

// A Sync details row's status pill. Exhaustive over the contract's
// `FileStatus`: the queue statuses get their own pill, and the statuses a
// queue row never carries share the neutral one.
export interface QueuePill {
  label: string
  color: string
  bgColor: string
  dot: boolean
}

// One label per status: statuses that look alike still read their own text.
const queuePillLabels: Record<FileStatus, string> = {
  [FileStatus.Pending]: ContractCopy.queuePillPending,
  [FileStatus.PendingDelete]: ContractCopy.queuePillPendingDelete,
  [FileStatus.Uploading]: ContractCopy.queuePillUploading,
  [FileStatus.Downloading]: ContractCopy.queuePillDownloading,
  [FileStatus.Synced]: ContractCopy.queuePillSynced,
  [FileStatus.ErrorUpload]: ContractCopy.queuePillErrorUpload,
  [FileStatus.ErrorDownload]: ContractCopy.queuePillErrorDownload,
  [FileStatus.ErrorSave]: ContractCopy.queuePillErrorSave,
  [FileStatus.Ignored]: ContractCopy.queuePillIgnored,
}

export function queuePillFor(status: FileStatus): QueuePill {
  const label = queuePillLabels[status]
  switch (status) {
    case FileStatus.Uploading:
      return { label, color: 'var(--accent-primary)', bgColor: 'var(--accent-subtle)', dot: true }
    case FileStatus.Downloading:
      return { label, color: 'var(--status-purple)', bgColor: 'var(--status-purple-bg)', dot: true }
    case FileStatus.ErrorUpload:
    case FileStatus.ErrorDownload:
      return { label, color: 'var(--status-warning)', bgColor: 'var(--status-warning-bg)', dot: true }
    case FileStatus.Pending:
    case FileStatus.PendingDelete:
    case FileStatus.Synced:
    case FileStatus.ErrorSave:
    case FileStatus.Ignored:
      return { label, color: 'var(--text-muted)', bgColor: 'var(--surface-border)', dot: false }
  }
}

// The plan's per-file limit in words, or null while the relay has not
// published one or the plan has none (`0`).
export function fileSizeLimitLabel(maxFileSize: number | undefined): string | null {
  return maxFileSize !== undefined && maxFileSize > 0 ? formatSize(maxFileSize) : null
}

// Why a row failed, in a few words. Exhaustive over the contract's
// `FailReason`.
const failReasonLabels: Record<FailReason, string> = {
  [FailReason.FileTooLarge]: ContractCopy.failReasonFileTooLarge,
  [FailReason.StorageFull]: ContractCopy.failReasonStorageFull,
  [FailReason.RelayRejected]: ContractCopy.failReasonRelayRejected,
  [FailReason.Unreadable]: ContractCopy.failReasonUnreadable,
  [FailReason.RelayUnavailable]: ContractCopy.failReasonRelayUnavailable,
  [FailReason.DownloadFailed]: ContractCopy.failReasonDownloadFailed,
}

// The reason label of a row: a too-large file names the plan's limit while
// the relay has published one (`maxFileSize`, the relay status's), every
// other reason its own words. Sync details and the Files tab say it.
export function failReasonLabel(reason: FailReason, maxFileSize: number | undefined): string {
  const limit = reason === FailReason.FileTooLarge ? fileSizeLimitLabel(maxFileSize) : null
  return limit ? fillCopy(ContractCopy.tooLargeForLimit, { size: limit }) : failReasonLabels[reason]
}

// File status (a folder page's Files tab and its inspector). Exhaustive over
// the contract's `FileStatus`: `pending_delete` shares `pending`'s colours and
// `ignored` is muted.
export interface FileStatusStyle {
  label: string
  color: string
  bgColor: string
}

const pendingColors = { color: 'var(--status-warning)', bgColor: 'var(--status-warning-bg)' }
const errorColors = { color: 'var(--status-error)', bgColor: 'var(--status-error-bg)' }

const fileStatusStyles: Record<FileStatus, FileStatusStyle> = {
  [FileStatus.Synced]: { label: ContractCopy.fileStatusSynced, color: 'var(--status-success)', bgColor: 'var(--status-success-bg)' },
  [FileStatus.Pending]: { label: ContractCopy.fileStatusPending, ...pendingColors },
  [FileStatus.PendingDelete]: { label: ContractCopy.fileStatusPendingDelete, ...pendingColors },
  [FileStatus.Uploading]: { label: ContractCopy.fileStatusUploading, color: 'var(--status-info)', bgColor: 'var(--status-info-bg)' },
  [FileStatus.Downloading]: { label: ContractCopy.fileStatusDownloading, color: 'var(--status-purple)', bgColor: 'var(--status-purple-bg)' },
  [FileStatus.ErrorUpload]: { label: ContractCopy.fileStatusErrorUpload, ...errorColors },
  [FileStatus.ErrorDownload]: { label: ContractCopy.fileStatusErrorDownload, ...errorColors },
  [FileStatus.ErrorSave]: { label: ContractCopy.fileStatusErrorSave, ...errorColors },
  [FileStatus.Ignored]: { label: ContractCopy.fileStatusIgnored, color: 'var(--text-muted)', bgColor: 'var(--surface-border)' },
}

const tooLargeFileStyle: FileStatusStyle = {
  label: ContractCopy.tooLarge,
  color: 'var(--status-warning)',
  bgColor: 'var(--status-warning-bg)',
}

// A Files tab row's style: its status's, except a file too large for the
// plan, which waits rather than fails and reads so, in the warning colours.
export function fileStatusStyle(file: Pick<TrackedFile, 'status' | 'fail_reason'>): FileStatusStyle {
  return isTooLarge(file.status, file.fail_reason) ? tooLargeFileStyle : fileStatusStyles[file.status]
}

// Relay connectivity copy, built from the daemon's stable code or reason;
// unknown codes get the general words.
// Settings' connection pill: the relay's status in a word and its tone.
// Signed out, or before the first status, it reads Disconnected.
export function connectionPill(status: RelayStatusInfo | null): { label: string; tone: StatusTone } {
  switch (status?.status) {
    case 'connected': return { label: ContractCopy.relayPillConnected, tone: 'fine' }
    case 'connecting': return { label: ContractCopy.relayPillConnecting, tone: 'busy' }
    case 'offline': return { label: relayOfflinePillLabel(status.offline_reason), tone: 'warning' }
    case 'error': return { label: relayErrorPillLabel(status.error?.code), tone: 'error' }
    default: return { label: ContractCopy.relayPillDisconnected, tone: 'quiet' }
  }
}

export function relayOfflinePillLabel(reason?: string): string {
  return reason === 'server' ? ContractCopy.relayOfflinePillServer : ContractCopy.relayOfflinePillOther
}

export function relayOfflineBody(reason?: string): string {
  return reason === 'server' ? ContractCopy.relayOfflineBodyServer : ContractCopy.relayOfflineBodyOther
}

export function relayErrorPillLabel(code?: string): string {
  switch (code) {
    case 'unauthorized': return ContractCopy.relayErrorPillUnauthorized
    case 'device_limit_exceeded': return ContractCopy.relayErrorPillDeviceLimit
    default: return ContractCopy.relayErrorPillOther
  }
}

// An unknown code gets the general headline, the daemon's own message going
// under it, as on Home's status card.
export function relayErrorHeadline(code: string | undefined): string {
  switch (code) {
    case 'unauthorized': return ContractCopy.relayErrorHeadlineUnauthorized
    case 'device_limit_exceeded': return ContractCopy.relayErrorHeadlineDeviceLimit
    default: return ContractCopy.relayErrorHeadlineOther
  }
}

// A folder's watch status in a word for its state label, or null for a status
// not received yet. `unarmed` and `on_demand` come only from an app that walks
// folders on demand, never from the daemon.
export function watchStatusLabel(status: string | undefined): string | null {
  switch (status) {
    case 'watching': return ContractCopy.watchBadgeWatching
    case 'paused': return ContractCopy.watchBadgePaused
    case 'degraded': return ContractCopy.watchBadgeDegraded
    case 'unarmed': return ContractCopy.watchBadgeUnarmed
    case 'on_demand': return ContractCopy.watchBadgeOnDemand
    case 'error': return ContractCopy.watchBadgeError
    default: return null
  }
}

// The line under a `degraded`, `unarmed` or `error` row; nothing for the other
// states. A reason outside the contract's set is shown as the daemon sent it,
// so an additive reason never hides.
export function watchStatusExplanation(status: string | undefined, reason: string | undefined): string | null {
  switch (status) {
    case 'degraded':
      return ContractCopy.watchExplainDegraded
    case 'unarmed':
      return ContractCopy.watchExplainUnarmed
    case 'error':
      switch (reason) {
        case 'root missing': return ContractCopy.watchExplainRootMissing
        case 'root is not a directory': return ContractCopy.watchExplainRootNotADirectory
        case 'root unreadable': return ContractCopy.watchExplainRootUnreadable
        case 'folder marker missing': return ContractCopy.watchExplainMarkerMissing
        case undefined: return ContractCopy.watchExplainError
        default: return reason
      }
    default:
      return null
  }
}

// The damaged configuration's copy: the daemon found `sync-folders.yaml`,
// could not use it and left it untouched. Exhaustive over the contract's
// `ConfigDamageReason`.
export const configDamageBody: Record<ConfigDamageReason, string> = {
  [ConfigDamageReason.Unreadable]: ContractCopy.configDamageBodyUnreadable,
  [ConfigDamageReason.Unparseable]: ContractCopy.configDamageBodyUnparseable,
  [ConfigDamageReason.Empty]: ContractCopy.configDamageBodyEmpty,
}

export const configDamageCopy = {
  headline: ContractCopy.configDamageHeadline,
  // Says the file was kept: the folder set and this device's identity are
  // still in it.
  preserved: ContractCopy.configDamagePreserved,
  cta: ContractCopy.configDamageCta,
}
