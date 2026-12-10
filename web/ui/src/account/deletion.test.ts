import { expect, test } from 'vitest'
import { confirmsDeletion } from './deletion.ts'

test('the account’s email confirms a deletion whatever its case and spaces', () => {
  expect(confirmsDeletion('  Person@example.COM ', 'person@example.com')).toBe(true)
})

test('another email does not confirm a deletion', () => {
  expect(confirmsDeletion('someone@example.com', 'person@example.com')).toBe(false)
})

test('nothing typed does not confirm a deletion', () => {
  expect(confirmsDeletion('', 'person@example.com')).toBe(false)
})
