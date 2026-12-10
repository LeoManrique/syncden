import type { FolderStorage } from './types.ts'

// The storage bars: Home's splits the account's files by folder, one segment
// per folder, and a folder's splits its own files; both then show what is
// kept besides them (older versions, deleted files, and blobs the relay is
// about to clean up), each a segment of its own. Every class counts against
// the plan.

export interface StorageSegment {
  key: string
  label: string
  bytes: number
  /** A CSS colour. */
  color: string
  /** The folder a folder segment stands for, so the legend can link to it. */
  folderId?: string
}

/** How many folders get a segment of their own; the rest share one. */
const FOLDERS_SHOWN = 4

// The folders' colours, in order. Blue, purple, green and orange: distinct
// from each other and from the greys of what is kept besides.
const FOLDER_COLORS = ['var(--accent-primary)', 'var(--status-purple)', 'var(--status-success)', 'var(--status-warning)']

// What is kept besides the current files, in the order the bars show it.
const KEPT: { key: string; label: string; color: string; bytes: (f: FolderStorage) => number }[] = [
  { key: 'older', label: 'Older versions', color: 'var(--text-muted)', bytes: (f) => f.older_bytes },
  { key: 'deleted', label: 'Deleted files', color: 'var(--text-faint)', bytes: (f) => f.deleted_bytes },
  { key: 'cleanup', label: 'Being cleaned up', color: 'var(--surface-border-strong)', bytes: (f) => f.cleanup_bytes },
]

/** Every byte a folder stores. */
export function folderTotal(folder: FolderStorage): number {
  return folder.current_bytes + folder.older_bytes + folder.deleted_bytes + folder.cleanup_bytes
}

/**
 * Home's segments: the largest folders first, the rest as one, then the
 * older versions, the deleted files and what awaits cleanup across folders.
 * Empty segments are left out.
 */
export function storageSegments(folders: FolderStorage[]): StorageSegment[] {
  const byCurrent = [...folders].filter((f) => f.current_bytes > 0).sort((a, b) => b.current_bytes - a.current_bytes)
  const segments: StorageSegment[] = byCurrent.slice(0, FOLDERS_SHOWN).map((f, i) => ({
    key: `folder:${f.folder_id}`,
    label: f.folder_id,
    bytes: f.current_bytes,
    color: FOLDER_COLORS[i],
    folderId: f.folder_id,
  }))
  const rest = byCurrent.slice(FOLDERS_SHOWN)
  const others: StorageSegment = {
    key: 'other-folders',
    label: rest.length === 1 ? '1 other folder' : `${rest.length} other folders`,
    bytes: sum(rest, (f) => f.current_bytes),
    color: 'var(--text-secondary)',
  }
  return [...segments, ...[others, ...kept(folders)].filter((s) => s.bytes > 0)]
}

/**
 * One folder's segments: its current files, then its older versions,
 * deleted files and what awaits cleanup. Empty segments are left out.
 */
export function folderSegments(folder: FolderStorage): StorageSegment[] {
  const current: StorageSegment = {
    key: 'current',
    label: 'Current files',
    bytes: folder.current_bytes,
    color: 'var(--accent-primary)',
  }
  return [current, ...kept([folder])].filter((s) => s.bytes > 0)
}

function kept(folders: FolderStorage[]): StorageSegment[] {
  return KEPT.map(({ key, label, color, bytes }) => ({ key, label, color, bytes: sum(folders, bytes) }))
}

function sum(folders: FolderStorage[], bytes: (f: FolderStorage) => number): number {
  return folders.reduce((total, f) => total + bytes(f), 0)
}

/** `part` as a whole percentage of `whole`, at least 1 when `part` is not 0. */
export function shareOf(part: number, whole: number): number {
  if (part <= 0 || whole <= 0) return 0
  return Math.min(100, Math.max(1, Math.round((part / whole) * 100)))
}
