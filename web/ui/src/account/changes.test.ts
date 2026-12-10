import { expect, test } from 'vitest'
import type { RecentChange } from './types.ts'
import { summarize } from './changes.ts'

function change(fields: Partial<RecentChange>): RecentChange {
  return {
    folder_id: 'photos',
    identity_id: 'i1',
    path: 'trips/rome.jpg',
    is_dir: false,
    kind: 'created',
    items: 0,
    at: '2026-10-03T12:00:00Z',
    device_id: 'd1',
    device: { name: 'laptop', os: 'darwin' },
    ...fields,
  }
}

test('a change names the file, its folder and path, and the device', () => {
  expect(summarize(change({}))).toMatchObject({ name: 'rome.jpg', what: 'Created', by: 'laptop', where: 'photos/trips' })
})

test('a change at the top of a folder is placed in the folder', () => {
  expect(summarize(change({ path: 'rome.jpg' })).where).toBe('photos')
})

test('on its folder\'s page a change names only the path inside it', () => {
  expect(summarize(change({}), true).where).toBe('trips')
})

test('on its folder\'s page a change at the top names no place', () => {
  expect(summarize(change({ path: 'rome.jpg' }), true).where).toBeNull()
})

test('a move reads as the apps read it', () => {
  expect(summarize(change({ kind: 'moved' })).what).toBe('Renamed')
})

test('a deleted folder says what it took', () => {
  expect(summarize(change({ kind: 'deleted', is_dir: true, path: 'trips', items: 3 })).what).toBe('Deleted with 3 items')
})

test('a deleted file says only that', () => {
  expect(summarize(change({ kind: 'deleted', items: 0 })).what).toBe('Deleted')
})

test('a folder delete that left the folder says what went', () => {
  expect(summarize(change({ kind: 'contents_deleted', is_dir: true, items: 1 })).what).toBe('1 item deleted inside')
})

test('a device that left the account is named as removed', () => {
  expect(summarize(change({ device: null })).by).toBe('a removed device')
})

test('a change no device made names none', () => {
  expect(summarize(change({ device: null, device_id: '' })).by).toBeNull()
})

test('a device without a name is named by its system', () => {
  expect(summarize(change({ device: { name: '', os: 'android' } })).by).toBe('Android device')
})

test('an iPhone without a name is named by its system', () => {
  expect(summarize(change({ device: { name: '', os: 'ios' } })).by).toBe('iOS device')
})
