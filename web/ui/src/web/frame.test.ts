import { expect, test } from 'vitest'
import { isUnder } from './frame'

test('the root holds only itself', () => {
  expect(isUnder('/', '/')).toBe(true)
})

test('the root does not hold another place', () => {
  expect(isUnder('/', '/devices')).toBe(false)
})

test('a place holds its own path', () => {
  expect(isUnder('/devices', '/devices')).toBe(true)
})

test('a place holds the pages under it', () => {
  expect(isUnder('/folders', '/folders/photos')).toBe(true)
})

test('a place does not hold a path that only starts like it', () => {
  expect(isUnder('/plan', '/planner')).toBe(false)
})
