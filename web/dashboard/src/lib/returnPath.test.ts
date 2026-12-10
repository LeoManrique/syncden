import { expect, test } from 'vitest'
import { returnPath } from './returnPath.ts'

test('a page of the app is returned to', () => {
  expect(returnPath('/devices')).toBe('/devices')
})

test('a page keeps its query', () => {
  expect(returnPath('/plan?checkout=success')).toBe('/plan?checkout=success')
})

test('no page means Home', () => {
  expect(returnPath(null)).toBe('/')
})

test('a full URL means Home', () => {
  expect(returnPath('https://example.com/devices')).toBe('/')
})

test('a path naming another host means Home', () => {
  expect(returnPath('//example.com/devices')).toBe('/')
})

test('a backslash path naming another host means Home', () => {
  expect(returnPath('/\\example.com')).toBe('/')
})

test('a path climbing out of the app stays inside it', () => {
  expect(returnPath('/../api/x')).toBe('/api/x')
})

test('the sign-in page means Home', () => {
  expect(returnPath('/sign-in?next=%2Fdevices')).toBe('/')
})
