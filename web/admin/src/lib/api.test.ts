import { expect, test } from 'vitest'
import { queryString } from './api.ts'

test('a query with nothing set adds nothing to the path', () => {
  expect(queryString({})).toBe('')
})

test('a query names only its set fields', () => {
  expect(queryString({ action: 'sign_in', actor: '', before: undefined })).toBe('?action=sign_in')
})

test('a query keeps a 0, which is a value', () => {
  expect(queryString({ max_file_size: 0 })).toBe('?max_file_size=0')
})

test('a query encodes its values', () => {
  expect(queryString({ actor: 'op+1@example.com' })).toBe('?actor=op%2B1%40example.com')
})
