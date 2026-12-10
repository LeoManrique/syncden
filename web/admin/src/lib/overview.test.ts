import { expect, test } from 'vitest'
import type { Overview } from './api.ts'
import { attentionItems, diskUsedPercent, statusCounts } from './overview.ts'

function overview(attention: Partial<Overview['attention']>, storage: Overview['storage'] = { used_bytes: 0 }): Overview {
  return {
    attention: { failed_events: 0, unmatched_events: 0, past_due: 0, overrides_ending: 0, disk_low: false, ...attention },
    counts: { users: 0, new_7d: 0, new_30d: 0, active_24h: 0, devices_24h: 0, plans: [], statuses: {} },
    storage,
    links: {},
  }
}

const finishedRun = {
  id: 1,
  trigger: 'schedule' as const,
  started_at: '2026-10-04T10:00:00Z',
  finished_at: '2026-10-04T10:01:00Z',
  users_checked: 10,
  users_changed: 0,
  users_failed: 0,
}

test('nothing needs attention when every count is zero', () => {
  expect(attentionItems(overview({}))).toEqual([])
})

test('failed events link to the failed events, past due accounts to the past due users', () => {
  const items = attentionItems(overview({ failed_events: 2, past_due: 1 }))
  expect(items.map((i) => [i.text, i.link])).toEqual([
    ['2 webhook events failed in the last 7 days.', { path: '/billing', search: '?outcome=failed' }],
    ['1 account is past due.', { path: '/users', search: '?status=past_due' }],
  ])
})

test('errors come before warnings', () => {
  const items = attentionItems(overview({ unmatched_events: 1, overrides_ending: 2, disk_low: true }))
  expect(items.map((i) => i.key)).toEqual(['disk_low', 'unmatched_events', 'overrides_ending'])
  expect(items.map((i) => i.tone)).toEqual(['error', 'warning', 'warning'])
})

test('ending overrides link to the user list of them', () => {
  const [item] = attentionItems(overview({ overrides_ending: 1 }))
  expect(item.text).toBe('1 plan override ends within 7 days.')
  expect(item.link).toEqual({ path: '/users', search: '?override=ending' })
})

test('a reconcile that corrected accounts is a warning, one that failed an error', () => {
  const [corrected] = attentionItems(overview({ reconcile: { ...finishedRun, users_changed: 2 } }))
  expect(corrected.text).toBe('The last reconcile corrected 2 accounts, so a webhook was missed.')
  expect(corrected.tone).toBe('warning')
  const [failed] = attentionItems(overview({ reconcile: { ...finishedRun, users_failed: 1 } }))
  expect(failed.text).toBe('The last reconcile failed for 1 account.')
  expect(failed.tone).toBe('error')
  const [stopped] = attentionItems(overview({ reconcile: { ...finishedRun, error: 'list_failed' } }))
  expect(stopped.text).toBe('The last reconcile stopped short.')
})

test('a low disk has no list to link to', () => {
  expect(attentionItems(overview({ disk_low: true }))[0].link).toBeNull()
})

test('statuses come in the filter’s order, others after, none left out but the empty', () => {
  const rows = statusCounts({ active: 3, none: 5, paused: 1, past_due: 0, incomplete: 2 })
  expect(rows.map((r) => [r.status, r.label, r.count])).toEqual([
    ['none', 'Never subscribed', 5],
    ['active', 'Active', 3],
    ['incomplete', 'Incomplete', 2],
    ['paused', 'Paused', 1],
  ])
})

test('the disk share in use, or none when the relay could not read the disk', () => {
  expect(diskUsedPercent({ used_bytes: 0, disk_total_bytes: 200, disk_free_bytes: 50 })).toBe(75)
  expect(diskUsedPercent({ used_bytes: 0 })).toBeNull()
})
