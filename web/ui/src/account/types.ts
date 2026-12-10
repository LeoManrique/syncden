// An account's devices, folders and changes as the relay sends them, to the
// dashboard for the signed-in account and to the console's user page for any.

/** One device signed in to the account. */
export interface Device {
  device_id: string
  /** The device's name, "" when it never reported one. */
  hostname: string
  /** The device's system as a Go `GOOS` token (`darwin`, `android`, …), or "". */
  os: string
  online: boolean
  last_seen: string
  /** The address it last reached the relay from, "" when none was recorded. */
  ip_address: string
  /** The ids of the folders it syncs. */
  folders: string[]
}

/** What one folder stores, by why it is kept (see `storage.ts`). */
export interface FolderStorage {
  folder_id: string
  current_bytes: number
  older_bytes: number
  deleted_bytes: number
  cleanup_bytes: number
}

/**
 * What the latest write to a file or folder did. `contents_deleted` is a
 * folder delete that left the folder standing, because it held something the
 * deleting device had not seen.
 */
export type ChangeKind = 'created' | 'modified' | 'moved' | 'deleted' | 'contents_deleted'

/** One of the recent changes, at the file's latest state. */
export interface RecentChange {
  folder_id: string
  /** The file within its folder; a path can name a deleted file and a new one. */
  identity_id: string
  path: string
  is_dir: boolean
  kind: ChangeKind
  /** For a folder delete, how many items it took with it. */
  items: number
  at: string
  /** The device that made it, "" for a restore. */
  device_id: string
  /** That device, or null when it is not on the account any more. */
  device: { name: string; os: string } | null
}

/** One folder of the account: what it stores, its files and its last change. */
export interface FolderSummary extends FolderStorage {
  /** Its live files, not the folders inside it or deleted files. */
  files: number
  /** The latest write to anything in it, null before its devices announce. */
  last_change_at: string | null
  /** When Syncden deletes its copy because no device syncs it, null while one does. */
  deletes_at: string | null
}
