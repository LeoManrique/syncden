// Runtime shape guards for push payloads, which reach a store as untyped JSON.
// A payload missing a required field or carrying an unknown enum value is a
// decode miss, and the caller falls back to re-fetching its snapshot. A
// string-typed status is only checked for being a string.
import { FailReason, FileEventType, FileStatus, FolderMode } from '@syncden/ui/contract/types'
import type {
  ConfigResponse,
  FileEventInfo,
  FolderWatchStatus,
  LoginStartedInfo,
  PendingDownload,
  PendingUpload,
  QueueStats,
  RelayStatusInfo,
} from '@syncden/ui/contract/types'
import type { VersionMismatch, WindowVisibility } from './host'

type FieldKind = 'string' | 'number' | 'boolean' | 'object'

// `typeof null` is 'object', so an object field also has to be non-null.
function hasFields(value: unknown, fields: Record<string, FieldKind>): value is Record<string, unknown> {
  if (typeof value !== 'object' || value === null) return false
  const record = value as Record<string, unknown>
  return Object.entries(fields).every(
    ([key, kind]) => typeof record[key] === kind && (kind !== 'object' || record[key] !== null),
  )
}

// The folder a per-folder push names (a queue row, a watch status), or null
// for a payload this build cannot read, which the caller cannot
// folder-filter.
export function payloadFolderId(payload: unknown): string | null {
  return hasFields(payload, { folder_id: 'string' }) ? (payload.folder_id as string) : null
}

function isMember<E extends Record<string, string>>(values: E, value: unknown): value is E[keyof E] {
  return typeof value === 'string' && Object.values(values).includes(value)
}

// An optional enum field: absent, or a member of its vocabulary.
function isAbsentOrMember<E extends Record<string, string>>(values: E, value: unknown): boolean {
  return value === undefined || isMember(values, value)
}

export function isPendingUpload(value: unknown): value is PendingUpload {
  return (
    hasFields(value, {
      folder_id: 'string',
      file_path: 'string',
      file_identity_id: 'string',
      file_size: 'number',
      updated_at: 'string',
    })
    && isMember(FileEventType, value.event_type)
    && isMember(FileStatus, value.status)
    && isAbsentOrMember(FailReason, value.fail_reason)
  )
}

// The download counterpart: no `event_type` (a fetch has no verb) and `file_size`
// only once settled, so neither is required here.
export function isPendingDownload(value: unknown): value is PendingDownload {
  return (
    hasFields(value, {
      folder_id: 'string',
      file_path: 'string',
      file_identity_id: 'string',
      updated_at: 'string',
    })
    && isMember(FileStatus, value.status)
    && isAbsentOrMember(FailReason, value.fail_reason)
  )
}

const uploadBuckets = {
  pending: 'number',
  uploading: 'number',
  retrying: 'number',
  too_large: 'number',
  total: 'number',
} as const
const downloadBuckets = { downloading: 'number', retrying: 'number', total: 'number' } as const

export function isQueueStats(value: unknown): value is QueueStats {
  return (
    hasFields(value, { uploads: 'object', downloads: 'object' })
    && hasFields(value.uploads, uploadBuckets)
    && hasFields(value.downloads, downloadBuckets)
  )
}

// The fields every `file:event` consumer reads (the feed row, the folder
// gate of the list stores); `id`, `old_path` and `from_device` are optional
// on the wire and left to the reader.
export function isFileEventInfo(value: unknown): value is FileEventInfo {
  return (
    hasFields(value, {
      event_id: 'string',
      relative_path: 'string',
      sync_folder: 'string',
      file_size: 'number',
      is_directory: 'boolean',
      created_at: 'string',
    })
    && isMember(FileEventType, value.event_type)
  )
}

// The `config:changed` payload: the folder list, each row with its id and
// the mode and include list the folder's rules editor branches on.
export function isConfigResponse(value: unknown): value is ConfigResponse {
  return (
    hasFields(value, { folders: 'object', global_ignore: 'object' })
    && Array.isArray(value.folders)
    && value.folders.every(
      (folder) =>
        hasFields(folder, { id: 'string', path: 'string', description: 'string' })
        && isMember(FolderMode, folder.mode)
        && Array.isArray(folder.include),
    )
    && Array.isArray(value.global_ignore)
  )
}

// The `relay:status-changed` payload: the fields the relay store and its
// readers branch on; the optional ones (`last_sync`, `error`, the user
// fields) are left to the reader.
export function isRelayStatusInfo(value: unknown): value is RelayStatusInfo {
  return hasFields(value, {
    status: 'string',
    device_id: 'string',
    relay_url: 'string',
    peer_count: 'number',
    authenticated: 'boolean',
  })
}

// The `folder:watch-status-changed` payload: the map key and the status
// word; `reason` is optional.
export function isFolderWatchStatus(value: unknown): value is FolderWatchStatus {
  return hasFields(value, { folder_id: 'string', status: 'string' })
}

// The `auth:login-started` payload: the URL the browser step opens.
export function isLoginStartedInfo(value: unknown): value is LoginStartedInfo {
  return hasFields(value, { auth_url: 'string' })
}

// The host's `window:visibility` sample.
export function isWindowVisibility(value: unknown): value is WindowVisibility {
  return hasFields(value, { visible: 'boolean', focused: 'boolean' })
}

// The host's `daemon:version-mismatch` payload: the two versions the
// relaunch issue prints.
export function isVersionMismatch(value: unknown): value is VersionMismatch {
  return hasFields(value, { daemon: 'string', gui: 'string' })
}
