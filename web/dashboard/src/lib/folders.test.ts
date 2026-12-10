import { expect, test } from 'vitest'
import type { Device, FolderSummary } from './api.ts'
import { folderFacts, syncedBy, syncedByLine, unsyncedNote } from './folders.ts'

const NOW = Date.parse('2026-10-03T12:00:00Z')
const DELETES_AT = '2026-10-12T12:00:00Z'

function device(name: string, folders: string[]): Device {
  return { device_id: name, hostname: name, os: 'darwin', online: true, last_seen: '2026-10-03T12:00:00Z', ip_address: '', folders }
}

function folder(fields: Partial<FolderSummary>): FolderSummary {
  return {
    folder_id: 'photos',
    current_bytes: 25,
    older_bytes: 0,
    deleted_bytes: 0,
    cleanup_bytes: 0,
    files: 3,
    last_change_at: '2026-10-03T10:00:00Z',
    deletes_at: null,
    ...fields,
  }
}

test('a folder is synced by the devices that list it', () => {
  const devices = [device('laptop', ['photos', 'notes']), device('phone', ['notes'])]
  expect(syncedBy('photos', devices).map((d) => d.device_id)).toEqual(['laptop'])
})

test('the devices that sync a folder read as a sentence', () => {
  expect(syncedByLine([device('laptop', []), device('phone', [])], null, 'en-US')).toBe('Synced by laptop and phone')
})

test('a folder no device syncs says so', () => {
  expect(syncedByLine([], null, 'en-US')).toBe('No device syncs it')
})

test('a folder no device syncs says when its copy is deleted', () => {
  expect(syncedByLine([], DELETES_AT, 'en-US')).toBe('No device syncs it · Deleted from Syncden on October 12, 2026')
})

test('a folder no device syncs tells how to keep it', () => {
  expect(unsyncedNote(DELETES_AT, 'en-US')).toBe('Syncden deletes its copy on October 12, 2026. Add it on a device before then to keep it.')
})

test('a folder the relay has not dated yet says its copy goes after 7 days', () => {
  expect(unsyncedNote(null, 'en-US')).toBe('Syncden deletes its copy 7 days after it finds no device syncs it.')
})

test('a folder states its files, its share and its last change', () => {
  expect(folderFacts(folder({}), 100, NOW)).toEqual(['3 files', '25% of your storage', 'Changed 2h ago'])
})

test('a folder that never changed states no change', () => {
  expect(folderFacts(folder({ last_change_at: null }), 100, NOW)).toEqual(['3 files', '25% of your storage'])
})

test('a folder that stores nothing takes none of the storage', () => {
  expect(folderFacts(folder({ current_bytes: 0 }), 100, NOW)[1]).toBe('0% of your storage')
})
