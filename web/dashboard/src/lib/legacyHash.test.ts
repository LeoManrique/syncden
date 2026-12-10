import { expect, test } from 'vitest'
import { legacyHashTarget } from './legacyHash.ts'

test('the devices link opens Devices', () => {
  expect(legacyHashTarget('#/devices')).toBe('/devices')
})

test('the old root opens Home', () => {
  expect(legacyHashTarget('#/')).toBe('/')
})

test('the folders list opens Folders', () => {
  expect(legacyHashTarget('#/folders')).toBe('/folders')
})

test('a folder keeps its id', () => {
  expect(legacyHashTarget('#/folders/my.photos')).toBe('/folders/my.photos')
})

test('an encoded folder id stays encoded once', () => {
  expect(legacyHashTarget('#/folders/a%20b')).toBe('/folders/a%20b')
})

test('a malformed folder id is taken as it is', () => {
  expect(legacyHashTarget('#/folders/%E0')).toBe('/folders/%25E0')
})

test('the old sign-in opens the sign-in page', () => {
  expect(legacyHashTarget('#/login')).toBe('/sign-in')
})

test('a page that is gone opens Home', () => {
  expect(legacyHashTarget('#/sync-queue')).toBe('/')
})

test('a query in the fragment is dropped', () => {
  expect(legacyHashTarget('#/devices?tab=all')).toBe('/devices')
})

test('a fragment that is not a route is left alone', () => {
  expect(legacyHashTarget('#main')).toBeNull()
})

test('no fragment is left alone', () => {
  expect(legacyHashTarget('')).toBeNull()
})
