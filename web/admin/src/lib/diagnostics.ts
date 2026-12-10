import type { ManifestEntry, StorageClass, StoredFile } from './api.ts'

// How a user page's diagnostics read: why a stored file is kept, what a
// manifest row is, and who sent or received a file.

// The storage split's words (Older versions, Deleted files, Being cleaned
// up), for one file.
const CLASSES: Record<StorageClass, { label: string; badge: string }> = {
  current: { label: 'Current file', badge: 'badge-success' },
  older: { label: 'Older version', badge: 'badge-neutral' },
  deleted: { label: 'Deleted file', badge: 'badge-neutral' },
  cleanup: { label: 'Being cleaned up', badge: 'badge-warning' },
}

/** Why a stored file is kept, in words, and its badge. */
export function storageClass(kept: StorageClass): { label: string; badge: string } {
  return CLASSES[kept]
}

/** Who sent a stored file: its device's name, its id when it has none, or that no device is named. */
export function uploaderOf(file: StoredFile): string {
  return file.uploader_hostname || file.uploader_device_id || 'no device'
}

/** A device by its name, or by its id when it never reported one. */
export function deviceLabel(hostname: string, deviceId: string): string {
  return hostname || deviceId || 'a device no longer listed'
}

/** What a manifest row is: a deleted file or folder, a folder, or a file. */
export function manifestKind(entry: ManifestEntry): { label: string; badge: string } | null {
  if (entry.is_deleted) return { label: entry.is_dir ? 'Deleted folder' : 'Deleted', badge: 'badge-neutral' }
  if (entry.is_dir) return { label: 'Folder', badge: 'badge-neutral' }
  return null
}
