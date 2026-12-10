import { expect, test } from 'vitest'
import { dayAfter, dayOf, formatDay, formatWhen, localMidnight } from './dates.ts'

test('a time reads in English in the reader’s order', () => {
  expect(formatWhen('2026-10-03T12:02:05Z', 'de-DE')).toMatch(/^3 Oct 2026/)
})

test('a time that does not parse shows as sent', () => {
  expect(formatWhen('soon', 'en-US')).toBe('soon')
})

test('a day reads in English in the reader’s order', () => {
  expect(formatDay('2026-11-01T12:00:00Z', 'en-US')).toBe('Nov 1, 2026')
})

test('a picked day starts at local midnight', () => {
  const start = localMidnight('2026-11-01')
  expect(start?.getHours()).toBe(0)
  expect(start?.getDate()).toBe(1)
})

test('a day that is not a real date has no midnight', () => {
  expect(localMidnight('2026-02-30')).toBeNull()
})

test('a date reads back as the day a date input takes', () => {
  expect(dayOf(new Date(2026, 10, 1, 15, 30))).toBe('2026-11-01')
})

test('the day after the last of a month is the first of the next', () => {
  expect(dayAfter(new Date(2026, 9, 31, 23, 59))).toBe('2026-11-01')
})
