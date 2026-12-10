import { expect, test } from 'vitest'
import { ApiError } from './api.ts'
import { deletionRefusal } from './accountDeletion.ts'

test('a refused email says it is not the account’s', () => {
  expect(deletionRefusal(new ApiError(400, 'some fields need fixing', 'invalid_fields', { email: 'x' }))).toBe(
    'That isn’t your account’s email.',
  )
})

test('an operator’s account says why it stays', () => {
  expect(deletionRefusal(new ApiError(409, 'refused', 'operator_account'))).toBe(
    'This account runs Syncden’s console, so it can’t be deleted until it no longer does.',
  )
})

test('a Stripe failure says nothing was deleted', () => {
  expect(deletionRefusal(new ApiError(502, 'stripe', 'stripe_failed'))).toBe(
    'Your subscription couldn’t be canceled just now, so nothing was deleted. Try again in a moment.',
  )
})

test('an unreachable relay says nothing was deleted', () => {
  expect(deletionRefusal(new ApiError(0, 'offline'))).toBe(
    'Couldn’t reach Syncden, so nothing was deleted. Check your connection and try again.',
  )
})
