import { expect, test } from 'vitest'
import type { ManifestEntry, StoredFile } from './api.ts'
import { deviceLabel, manifestKind, storageClass, uploaderOf } from './diagnostics.ts'

function storedFile(fields: Partial<StoredFile>): StoredFile {
  return {
    file_id: 'f1',
    folder_id: 'docs',
    file_path: 'a.txt',
    file_hash: 'h',
    file_size: 1,
    uploaded_at: '2026-10-04T12:00:00Z',
    uploader_device_id: '',
    uploader_hostname: '',
    downloads: 0,
    class: 'current',
    ...fields,
  }
}

function entry(fields: Partial<ManifestEntry>): ManifestEntry {
  return {
    file_identity_id: 'i1',
    file_path: 'a.txt',
    file_hash: 'h',
    file_size: 1,
    last_modified: '2026-10-04T12:00:00Z',
    updated_by_device: 'd1',
    is_deleted: false,
    is_dir: false,
    change_seq: 1,
    content_seq: 1,
    ...fields,
  }
}

test('a stored file named by nothing reads as being cleaned up, as a warning', () => {
  expect(storageClass('cleanup')).toEqual({ label: 'Being cleaned up', badge: 'badge-warning' })
})

test('a stored version of a deleted file reads as a deleted file', () => {
  expect(storageClass('deleted').label).toBe('Deleted file')
})

test('a stored file names its uploader by name first', () => {
  expect(uploaderOf(storedFile({ uploader_device_id: 'd1', uploader_hostname: 'laptop' }))).toBe('laptop')
})

test('a stored file whose uploader has no name names its id', () => {
  expect(uploaderOf(storedFile({ uploader_device_id: 'd1' }))).toBe('d1')
})

test('a stored file no device is named for says so', () => {
  expect(uploaderOf(storedFile({}))).toBe('no device')
})

test('a delivery to a device with no name names its id', () => {
  expect(deviceLabel('', 'd2')).toBe('d2')
})

test('a live file of the manifest has no kind badge', () => {
  expect(manifestKind(entry({}))).toBeNull()
})

test('a folder of the manifest reads as one', () => {
  expect(manifestKind(entry({ is_dir: true }))?.label).toBe('Folder')
})

test('a deleted file of the manifest reads as deleted', () => {
  expect(manifestKind(entry({ is_deleted: true }))?.label).toBe('Deleted')
})

test('a deleted folder of the manifest reads as one', () => {
  expect(manifestKind(entry({ is_deleted: true, is_dir: true }))?.label).toBe('Deleted folder')
})
