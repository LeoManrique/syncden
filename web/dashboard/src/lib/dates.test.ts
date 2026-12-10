import { expect, test } from 'vitest'
import { formatDate } from './dates.ts'

// 21 September 2026, 14:13 UTC.
const A_DATE = 1_790_000_000

test('a date reads in English in the reader\'s order', () => {
  expect(formatDate(A_DATE, 'de-DE')).toBe('21 September 2026')
})

test('a date reads month first for a reader in the US', () => {
  expect(formatDate(A_DATE, 'en-US')).toBe('September 21, 2026')
})
