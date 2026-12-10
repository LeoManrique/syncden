import { formatTimeAgo, joinNames, pluralize } from '@syncden/ui/utils/format'
import type { Device, FolderSummary } from './api.ts'
import { deviceName } from '@syncden/ui/account/devices.ts'
import { folderTotal, shareOf } from '@syncden/ui/account/storage.ts'
import { formatDate } from './dates.ts'

// How the Folders page and a folder's page describe a folder. The relay
// stores no folder names, so a folder goes by its id.

/** The devices among `devices` that sync `folderId`. */
export function syncedBy(folderId: string, devices: Device[]): Device[] {
  return devices.filter((d) => d.folders.includes(folderId))
}

/**
 * Which devices sync the folder, as a sentence; for a folder none syncs, when
 * Syncden deletes its copy (`deletesAt`, null before the relay dates it).
 */
export function syncedByLine(devices: Device[], deletesAt: string | null, locale: string): string {
  if (devices.length > 0) return `Synced by ${joinNames(devices.map((d) => deviceName(d.hostname, d.os)))}`
  if (deletesAt === null) return 'No device syncs it'
  return `No device syncs it · Deleted from Syncden on ${deletionDate(deletesAt, locale)}`
}

/**
 * What happens to a folder no device syncs, under its empty device list:
 * Syncden deletes its copy on `deletesAt`, or, before the relay dates it, 7
 * days after it does.
 */
export function unsyncedNote(deletesAt: string | null, locale: string): string {
  if (deletesAt === null) return 'Syncden deletes its copy 7 days after it finds no device syncs it.'
  return `Syncden deletes its copy on ${deletionDate(deletesAt, locale)}. Add it on a device before then to keep it.`
}

// The day a folder's copy is deleted, from the relay's RFC 3339 stamp.
function deletionDate(deletesAt: string, locale: string): string {
  return formatDate(Date.parse(deletesAt) / 1000, locale)
}

/**
 * The folder's facts, in order: its files, its share of what the account
 * stores, and when it last changed (left out before its first change).
 */
export function folderFacts(folder: FolderSummary, usedBytes: number, now: number): string[] {
  const facts = [pluralize(folder.files, 'file'), `${shareOf(folderTotal(folder), usedBytes)}% of your storage`]
  if (folder.last_change_at !== null) facts.push(`Changed ${formatTimeAgo(folder.last_change_at, now).label}`)
  return facts
}
