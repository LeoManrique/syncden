import { expect, test } from 'vitest'
import type { FolderStorage } from './types.ts'
import { folderSegments, folderTotal, shareOf, storageSegments } from './storage.ts'

function folder(id: string, current: number, older = 0, deleted = 0, cleanup = 0): FolderStorage {
  return { folder_id: id, current_bytes: current, older_bytes: older, deleted_bytes: deleted, cleanup_bytes: cleanup }
}

test('the folders come largest first, each with its own colour', () => {
  const segments = storageSegments([folder('notes', 10), folder('photos', 30)])
  expect(segments.map((s) => s.label)).toEqual(['photos', 'notes'])
  expect(segments[0].color).not.toBe(segments[1].color)
  expect(segments[0].folderId).toBe('photos')
})

test('older versions and deleted files are summed across folders apart from them', () => {
  const segments = storageSegments([folder('a', 10, 3, 1), folder('b', 20, 2, 4)])
  expect(segments.find((s) => s.key === 'older')?.bytes).toBe(5)
  expect(segments.find((s) => s.key === 'deleted')?.bytes).toBe(5)
})

test('folders past the first four share one segment', () => {
  const segments = storageSegments([1, 2, 3, 4, 5, 6].map((n) => folder(`f${n}`, n * 10)))
  expect(segments.map((s) => s.label)).toEqual(['f6', 'f5', 'f4', 'f3', '2 other folders'])
  expect(segments[4].bytes).toBe(30)
})

test('one folder past the first four reads as one other folder', () => {
  const segments = storageSegments([1, 2, 3, 4, 5].map((n) => folder(`f${n}`, n)))
  expect(segments[4].label).toBe('1 other folder')
})

test('empty segments are left out', () => {
  const segments = storageSegments([folder('a', 10), folder('b', 0, 5)])
  expect(segments.map((s) => s.key)).toEqual(['folder:a', 'older'])
})

test('what awaits cleanup shows only when there is some', () => {
  const segments = storageSegments([folder('a', 1, 0, 0, 7)])
  expect(segments[segments.length - 1]).toMatchObject({ key: 'cleanup', bytes: 7 })
})

test('the segments add up to everything stored', () => {
  const folders = [folder('a', 10, 3, 1, 1), folder('b', 20, 2, 4), ...[1, 2, 3, 4].map((n) => folder(`c${n}`, n))]
  const total = folders.reduce((t, f) => t + f.current_bytes + f.older_bytes + f.deleted_bytes + f.cleanup_bytes, 0)
  expect(storageSegments(folders).reduce((t, s) => t + s.bytes, 0)).toBe(total)
})

test('a folder splits into its current files and what it keeps besides', () => {
  const segments = folderSegments(folder('photos', 10, 3, 2, 1))
  expect(segments.map((s) => [s.key, s.bytes])).toEqual([
    ['current', 10],
    ['older', 3],
    ['deleted', 2],
    ['cleanup', 1],
  ])
})

test('a folder leaves out its empty segments', () => {
  expect(folderSegments(folder('photos', 0, 0, 5)).map((s) => s.key)).toEqual(['deleted'])
})

test('a folder total is every class', () => {
  expect(folderTotal(folder('photos', 10, 3, 2, 1))).toBe(16)
})

test('a share is a whole percentage', () => {
  expect(shareOf(1, 3)).toBe(33)
})

test('a share of something is never shown as none', () => {
  expect(shareOf(1, 1000)).toBe(1)
})

test('a share of nothing is none', () => {
  expect(shareOf(0, 10)).toBe(0)
})

test('a share of an empty whole is none', () => {
  expect(shareOf(5, 0)).toBe(0)
})
