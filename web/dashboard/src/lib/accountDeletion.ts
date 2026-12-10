import { ApiError } from './api.ts'

// How a refused or failed deletion of the account reads.

/** What the dialog says when the deletion failed or was refused; nothing was deleted in any of them. */
export function deletionRefusal(err: unknown): string {
  if (!(err instanceof ApiError)) return 'Couldn’t delete your account. Try again.'
  switch (err.code) {
    case 'invalid_fields':
      return 'That isn’t your account’s email.'
    case 'operator_account':
      return 'This account runs Syncden’s console, so it can’t be deleted until it no longer does.'
    case 'stripe_failed':
      return 'Your subscription couldn’t be canceled just now, so nothing was deleted. Try again in a moment.'
    case 'billing_off':
      return 'Your subscription can’t be canceled right now, so nothing was deleted. Try again later.'
  }
  if (err.unreachable) return 'Couldn’t reach Syncden, so nothing was deleted. Check your connection and try again.'
  return 'Couldn’t delete your account. Try again.'
}
