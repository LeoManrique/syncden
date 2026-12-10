import { expect, test } from 'vitest'
import type { ConsoleUser } from './api.ts'
import {
  billingLines,
  daysLabel,
  isUserFiltered,
  noUserFilters,
  planSourceLine,
  statusBadge,
  statusLabel,
  userFiltersFrom,
  userQueryFor,
  userSearchFor,
  usersSearch,
} from './users.ts'

function user(fields: Partial<ConsoleUser>): ConsoleUser {
  return {
    id: 'u1',
    email: 'ana@example.com',
    name: 'Ana',
    picture: '',
    joined: '2026-09-01T10:00:00Z',
    last_sign_in: '2026-10-01T10:00:00Z',
    plan: { id: 'pro', name: 'Pro' },
    plan_source: 'stripe',
    subscription_plan: { id: 'pro', name: 'Pro' },
    billing: { status: 'active', has_used_trial: true, mode: 'test' },
    usage: { used_bytes: 0, storage_bytes: 0, devices: 0, max_devices: 1, max_file_size: 0, folders: [] },
    devices: [],
    folders: [],
    recent_changes: [],
    ...fields,
  }
}

test('filters read from the address', () => {
  const params = new URLSearchParams('q=ana&plan=pro&status=none&override=ending&joined=7&active=1&sort=storage&page=3')
  expect(userFiltersFrom(params)).toEqual({
    q: 'ana',
    plan: 'pro',
    status: 'none',
    override: 'ending',
    joined: 7,
    active: 1,
    sort: 'storage',
    page: 3,
  })
})

test('an address override or day span that is not one filters nothing', () => {
  const params = new URLSearchParams('override=soon&joined=0&active=3651')
  expect(userFiltersFrom(params)).toEqual(noUserFilters)
  expect(userFiltersFrom(new URLSearchParams('joined=1.5')).joined).toBe(0)
})

test('an address sort or page that is not one filters nothing', () => {
  const params = new URLSearchParams('sort=email&page=-2')
  expect(userFiltersFrom(params)).toEqual(noUserFilters)
})

test('the newest-first order named in the address reads as the default', () => {
  expect(userFiltersFrom(new URLSearchParams('sort=joined')).sort).toBe('')
})

test('the address keeps only the filters set, and no first page', () => {
  expect(userSearchFor({ ...noUserFilters, plan: 'pro', override: '1' })).toBe('?plan=pro&override=1')
  expect(userSearchFor(noUserFilters)).toBe('')
})

test('a link to the list sets only the filters it names', () => {
  expect(usersSearch({ joined: 30 })).toBe('?joined=30')
  expect(usersSearch({ status: 'past_due' })).toBe('?status=past_due')
  expect(usersSearch({ override: 'ending' })).toBe('?override=ending')
})

test('a day span reads in words', () => {
  expect(daysLabel(1)).toBe('In the last 24 hours')
  expect(daysLabel(30)).toBe('In the last 30 days')
})

test('the relay is asked for a later page by number', () => {
  expect(userQueryFor({ ...noUserFilters, page: 2 }).page).toBe(2)
})

test('the sort and the page filter nothing', () => {
  expect(isUserFiltered({ ...noUserFilters, sort: 'active', page: 2 })).toBe(false)
  expect(isUserFiltered({ ...noUserFilters, override: '1' })).toBe(true)
  expect(isUserFiltered({ ...noUserFilters, joined: 7 })).toBe(true)
  expect(isUserFiltered({ ...noUserFilters, active: 1 })).toBe(true)
})

test('a status reads in words, and an unknown one as sent', () => {
  expect(statusLabel('past_due')).toBe('Past due')
  expect(statusLabel('')).toBe('No subscription')
  expect(statusLabel('later')).toBe('later')
})

test('a failed payment wears an error badge', () => {
  expect(statusBadge('unpaid')).toBe('badge-error')
  expect(statusBadge('trialing')).toBe('badge-success')
})

test('an override says who set it, until when, and over which plan', () => {
  const u = user({
    plan: { id: 'team', name: 'Team' },
    plan_source: 'override',
    override: { plan: { id: 'team', name: 'Team' }, reason: 'support', until: '2026-11-01T12:00:00Z', by: 'op@example.com' },
  })
  expect(planSourceLine(u, 'en-US')).toBe('An override by op@example.com, until Nov 1, 2026, over Pro.')
})

test('a canceling subscription says when it ends instead of renewing', () => {
  const u = user({
    billing: { status: 'active', cancel_at: '2026-11-01T12:00:00Z', current_period_end: '2026-11-01T12:00:00Z', has_used_trial: false, currency: 'eur', mode: 'test' },
  })
  expect(billingLines(u, 'en-US')).toEqual(['Ends Nov 1, 2026, set to cancel', 'Billed in EUR', 'Trial not used'])
})
