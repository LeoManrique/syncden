import { expect, test } from 'vitest'
import type { AuditEntry } from './api.ts'
import { actionOf, actorOf, dayRange, filtersFrom, isFiltered, isKnownAction, noAuditFilters, queryFor, reasonOf, searchFor } from './audit.ts'

function entry(action: string): AuditEntry {
  return { id: 1, at: '2026-10-03T12:02:05Z', actor_id: 'u1', actor_email: 'op@example.com', action, ip: '203.0.113.9', request_id: 'r1' }
}

test('a sign-in reads as one', () => {
  expect(actionOf(entry('sign_in'))).toBe('Signed in')
})

test('a refused sign-in says why', () => {
  expect(reasonOf(entry('sign_in_refused'))).toBe('This Google account is not an operator.')
})

test('a refused session says why', () => {
  expect(reasonOf(entry('access_refused'))).toBe('The account is no longer an operator, so its session ended.')
})

test('an account signing itself out everywhere says it ended the console sessions', () => {
  expect(reasonOf({ ...entry('signed_out_everywhere'), target_user_id: 'u1' })).toBe(
    'The account signed itself out everywhere, which ended its console sessions too.',
  )
})

test('a sign-out everywhere by an operator says an operator made it', () => {
  expect(reasonOf({ ...entry('signed_out_everywhere'), target_user_id: 'u2' })).toBe(
    'An operator signed the account out everywhere, which ended its console sessions too.',
  )
})

test('a device an operator removed reads as one', () => {
  expect(actionOf(entry('user_device_remove'))).toBe('Device removed')
})

test('an account an operator deleted reads as deleted', () => {
  expect(actionOf(entry('user_delete'))).toBe('Account deleted')
})

test('each diagnostic read is named', () => {
  for (const action of ['user_stored_files_view', 'user_deliveries_view', 'user_manifest_view']) {
    expect(isKnownAction(entry(action))).toBe(true)
  }
})

test('an account deleted from the dashboard says its owner deleted it', () => {
  expect(actionOf(entry('account_deleted'))).toBe('Account deleted')
  expect(reasonOf(entry('account_deleted'))).toBe('The account was deleted by its owner from the dashboard.')
})

test('a sign-out gives no reason', () => {
  expect(reasonOf(entry('sign_out'))).toBe('')
})

test('an action the console does not know reads as another action', () => {
  expect(actionOf(entry('cache_flush'))).toBe('Other action')
})

test('an action the console does not know shows its key under Details', () => {
  expect(isKnownAction(entry('cache_flush'))).toBe(false)
})

test('an action the console knows needs no key under Details', () => {
  expect(isKnownAction(entry('sign_in'))).toBe(true)
})

test('a day range runs from the start of the first day to the start of the day after the last', () => {
  const { from, to } = dayRange('2026-10-01', '2026-10-03')
  expect(new Date(from!).getTime()).toBe(new Date(2026, 9, 1).getTime())
  expect(new Date(to!).getTime()).toBe(new Date(2026, 9, 4).getTime())
})

test('an empty day leaves its side open', () => {
  expect(dayRange('', '')).toEqual({})
})

test('a day that does not parse leaves its side open', () => {
  expect(dayRange('yesterday', '')).toEqual({})
})

test('a day that is not a real date leaves its side open', () => {
  expect(dayRange('2026-02-30', '')).toEqual({})
})

test('a day before the year 100 keeps its year', () => {
  const { from } = dayRange('0050-01-01', '')
  expect(new Date(from!).getFullYear()).toBe(50)
})

test('an address day that is not a real date filters nothing', () => {
  expect(filtersFrom(new URLSearchParams('from=2026-13-01&to=soon'))).toEqual(noAuditFilters)
})

test('filters read from the address', () => {
  expect(filtersFrom(new URLSearchParams('action=sign_in&actor=op%40example.com'))).toEqual({ ...noAuditFilters, action: 'sign_in', actor: 'op@example.com' })
})

test('an address without filters filters nothing', () => {
  expect(isFiltered(filtersFrom(new URLSearchParams('')))).toBe(false)
})

test('the address keeps only the filters set', () => {
  expect(searchFor({ ...noAuditFilters, from: '2026-10-01' })).toBe('?from=2026-10-01')
})

test('no filters keep no query in the address', () => {
  expect(searchFor(noAuditFilters)).toBe('')
})

test('the relay is asked for the days as instants', () => {
  const query = queryFor({ ...noAuditFilters, from: '2026-10-01' })
  expect(new Date(query.from!).getTime()).toBe(new Date(2026, 9, 1).getTime())
  expect(query.to).toBeUndefined()
})

test('a user page’s link narrows the log to its account', () => {
  const values = filtersFrom(new URLSearchParams('target_user=1234'))
  expect(values.target_user).toBe('1234')
  expect(isFiltered(values)).toBe(true)
  expect(searchFor(values)).toBe('?target_user=1234')
  expect(queryFor(values).target_user).toBe('1234')
})

test('an entry the relay made names the relay', () => {
  expect(actorOf({ ...entry('plan_override_ended'), actor_id: 'relay', actor_email: '' })).toBe('Syncden, on its own')
})

test('an entry an operator made names their email', () => {
  expect(actorOf(entry('plan_override_set'))).toBe('op@example.com')
})

test('an ended override says why it ended', () => {
  expect(reasonOf(entry('plan_override_ended'))).toBe('Its end passed, so the relay cleared it.')
})

test('a correction the reconcile made says why', () => {
  expect(reasonOf(entry('reconcile_fix'))).toBe('The reconcile found the subscription out of step with Stripe and corrected it.')
})

test('a folder the relay emptied says why', () => {
  expect(actionOf(entry('folder_emptied'))).toBe('Folder emptied')
  expect(reasonOf(entry('folder_emptied'))).toBe('No device synced the folder for 7 days, so the relay deleted what it stored of it.')
})

test('a payload opening reads in words', () => {
  expect(actionOf(entry('webhook_payload_view'))).toBe('Webhook payload opened')
})
