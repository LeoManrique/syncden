import { expect, test } from 'vitest'
import type { ReconcileRun, SyncAnswer, WebhookEvent } from './api.ts'
import {
  eventFiltersFrom,
  eventSearchFor,
  eventTypeLabel,
  isEventFiltered,
  isKnownReason,
  noEventFilters,
  outcomeBadge,
  outcomeLabel,
  reasonOf,
  runErrorOf,
  runTally,
  runTrigger,
  syncChangedNothing,
  syncItemLine,
} from './billing.ts'

function event(fields: Partial<WebhookEvent>): WebhookEvent {
  return {
    id: 'evt_1',
    type: 'customer.subscription.updated',
    outcome: 'applied',
    attempts: 1,
    received_at: '2026-10-04T10:00:00Z',
    last_attempt_at: '2026-10-04T10:00:00Z',
    ...fields,
  }
}

function run(fields: Partial<ReconcileRun>): ReconcileRun {
  return {
    id: 1,
    trigger: 'schedule',
    started_at: '2026-10-04T10:00:00Z',
    finished_at: '2026-10-04T10:01:00Z',
    users_checked: 12,
    users_changed: 1,
    users_failed: 0,
    ...fields,
  }
}

const nothing: SyncAnswer = { created: [], updated: [], archived: [], archived_in_stripe: [], incomplete: false }

test('filters read from the address', () => {
  const params = new URLSearchParams('outcome=failed&type=invoice.payment_failed&user=u1')
  expect(eventFiltersFrom(params)).toEqual({ outcome: 'failed', type: 'invoice.payment_failed', user: 'u1' })
})

test('an address outcome that is not one filters nothing', () => {
  expect(eventFiltersFrom(new URLSearchParams('outcome=lost'))).toEqual(noEventFilters)
})

test('the address keeps only the filters set', () => {
  expect(eventSearchFor({ ...noEventFilters, outcome: 'no_user' })).toBe('?outcome=no_user')
  expect(eventSearchFor(noEventFilters)).toBe('')
})

test('the account filter narrows the list', () => {
  expect(isEventFiltered({ ...noEventFilters, user: 'u1' })).toBe(true)
  expect(isEventFiltered(noEventFilters)).toBe(false)
})

test('an outcome reads in words, and an unknown one as sent', () => {
  expect(outcomeLabel('no_user')).toBe('No matching user')
  expect(outcomeLabel('later')).toBe('later')
})

test('a failed event wears an error badge, an unmatched one a warning', () => {
  expect(outcomeBadge('failed')).toBe('badge-error')
  expect(outcomeBadge('no_user')).toBe('badge-warning')
  expect(outcomeBadge('ignored')).toBe('badge-neutral')
})

test('an event type reads in words, and an unknown one as sent', () => {
  expect(eventTypeLabel('customer.subscription.deleted')).toBe('Subscription ended')
  expect(eventTypeLabel('charge.refunded')).toBe('charge.refunded')
})

test('a reason reads as a sentence', () => {
  expect(reasonOf(event({ outcome: 'no_user', reason: 'unknown_customer' }))).toBe('No account is linked to this Stripe customer.')
  expect(reasonOf(event({}))).toBe('')
})

test('an event of a deleted account says why its payload is gone', () => {
  expect(reasonOf(event({ outcome: 'ignored', reason: 'customer_deleted' }))).toBe(
    'The customer was deleted with its account, so nothing of the event was kept but its type.',
  )
})

test('a reason the console does not know reads as nothing, its code under Details', () => {
  const e = event({ outcome: 'failed', reason: 'disk_full' })
  expect(reasonOf(e)).toBe('')
  expect(isKnownReason(e)).toBe(false)
  expect(isKnownReason(event({}))).toBe(true)
})

test('a synced price names its plan, currency and start', () => {
  const line = syncItemLine({ plan: { id: 'pro', name: 'Pro' }, kind: 'price', currency: 'eur', starts_at: '2026-11-01T12:00:00Z' }, 'en-US')
  expect(line).toBe('Pro’s EUR price from Nov 1, 2026')
  expect(syncItemLine({ plan: { id: 'pro', name: 'Pro' }, kind: 'product' }, 'en-US')).toBe('Pro’s product')
})

test('a sync that did nothing says so', () => {
  expect(syncChangedNothing(nothing)).toBe(true)
  expect(syncChangedNothing({ ...nothing, archived_in_stripe: [{ plan: { id: 'pro', name: 'Pro' }, kind: 'price' }] })).toBe(false)
})

test('a run says what it checked, corrected and failed for', () => {
  expect(runTally(run({}))).toBe('Checked 12 accounts, corrected 1, failed for 0.')
  expect(runTally(run({ users_checked: 1 }))).toBe('Checked 1 account, corrected 1, failed for 0.')
})

test('a run that stopped short says why', () => {
  expect(runErrorOf(run({ error: 'timed_out' }))).toBe('It ran out of time and stopped. The next run starts over.')
  expect(runErrorOf(run({ error: 'eaten' }))).toBe('It stopped short (eaten).')
  expect(runErrorOf(run({}))).toBe('')
})

test('a run names who started it', () => {
  expect(runTrigger(run({}))).toBe('Scheduled')
  expect(runTrigger(run({ trigger: 'operator', started_by: 'op@example.com' }))).toBe('Run by op@example.com')
})
