import { ApiError } from '@syncden/ui/web/http.ts'
import { SignInDeclined } from '@syncden/ui/web/recentSignIn.svelte.ts'

// What a page says when a change it sent was refused, by the relay's error
// code. The relay's own message stays in the browser's console.

const REFUSALS: Record<string, string> = {
  invalid_fields: 'Some fields need fixing.',
  plan_exists: 'A plan with this id exists. Pick another.',
  free_plan: 'The Free plan can’t take this change.',
  plan_retired: 'This plan is retired, so it takes no new price.',
  price_start_taken: 'Another price in this currency starts then. Pick another date.',
  price_started: 'This price has taken effect, so it can’t change. Reload to see it.',
  stripe_failed: 'Stripe didn’t take the change, so nothing was saved. Try again in a moment.',
  billing_off: 'Billing is off on this relay.',
  no_subscription: 'This account has no subscription to read from Stripe.',
  reconcile_running: 'A reconcile is running. Its result shows here when it ends.',
  sync_running: 'A sync to Stripe is running. Try again when it ends.',
  reauth_required: 'This change needs a recent sign-in. Try again and sign in when asked.',
  operator_account: 'This account is an operator’s, so it can’t be deleted.',
}

/**
 * Why `doing` failed ("save the plan"), as a sentence; null when the
 * operator declined to sign in again, which sent nothing and needs no word.
 */
export function refusalOf(err: unknown, doing: string): string | null {
  if (err instanceof SignInDeclined) return null
  if (!(err instanceof ApiError) || err.unreachable) return 'Couldn’t reach Syncden. Check your connection and try again.'
  if (err.code in REFUSALS) return REFUSALS[err.code]
  if (err.status === 404) return 'It wasn’t found. Reload the page.'
  return `Couldn’t ${doing}. Try again.`
}

/** The relay's message for each field it refused, empty for any other failure. */
export function fieldErrorsOf(err: unknown): Record<string, string> {
  return err instanceof ApiError ? err.fields : {}
}
