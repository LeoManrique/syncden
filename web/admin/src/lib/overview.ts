import { pluralize } from '@syncden/ui/utils/format'
import type { Overview } from './api.ts'
import { statusFilters, statusLabel } from './users.ts'

// How the Overview reads the relay's figures: what needs attention, each
// with the list that holds it, and the subscriptions by status.

/** A page an Overview line links to: a section's path and the address query that filters it. */
export interface OverviewLink {
  path: '/users' | '/billing'
  /** `?…` or `#…`, "" for none. */
  search: string
}

/** Something that needs the operator: a sentence, how serious it is, and where to look. */
export interface AttentionItem {
  key: string
  text: string
  tone: 'error' | 'warning'
  /** Null when no list holds it. */
  link: OverviewLink | null
}

// "is" or "are", for count things.
function isAre(count: number): string {
  return count === 1 ? 'is' : 'are'
}

/** What needs attention, the most serious first; empty when nothing does. */
export function attentionItems(overview: Overview): AttentionItem[] {
  const a = overview.attention
  const items: AttentionItem[] = []
  if (a.failed_events > 0) {
    items.push({
      key: 'failed_events',
      text: `${pluralize(a.failed_events, 'webhook event')} failed in the last 7 days.`,
      tone: 'error',
      link: { path: '/billing', search: '?outcome=failed' },
    })
  }
  if (a.past_due > 0) {
    items.push({
      key: 'past_due',
      text: `${pluralize(a.past_due, 'account')} ${isAre(a.past_due)} past due.`,
      tone: 'error',
      link: { path: '/users', search: '?status=past_due' },
    })
  }
  if (a.reconcile) {
    const run = a.reconcile
    const failed = run.error !== undefined || run.users_failed > 0
    let text: string
    if (run.error) text = 'The last reconcile stopped short.'
    else if (run.users_failed > 0) text = `The last reconcile failed for ${pluralize(run.users_failed, 'account')}.`
    else text = `The last reconcile corrected ${pluralize(run.users_changed, 'account')}, so a webhook was missed.`
    items.push({ key: 'reconcile', text, tone: failed ? 'error' : 'warning', link: { path: '/billing', search: '#reconcile' } })
  }
  if (a.disk_low) {
    items.push({ key: 'disk_low', text: 'Less than 20 % of the disk is free.', tone: 'error', link: null })
  }
  if (a.unmatched_events > 0) {
    items.push({
      key: 'unmatched_events',
      text: `${pluralize(a.unmatched_events, 'webhook event')} matched no account in the last 7 days.`,
      tone: 'warning',
      link: { path: '/billing', search: '?outcome=no_user' },
    })
  }
  if (a.overrides_ending > 0) {
    items.push({
      key: 'overrides_ending',
      text: `${pluralize(a.overrides_ending, 'plan override')} end${a.overrides_ending === 1 ? 's' : ''} within 7 days.`,
      tone: 'warning',
      link: { path: '/users', search: '?override=ending' },
    })
  }
  return items
}

/** A subscription status and how many accounts have it. */
export interface StatusCount {
  status: string
  label: string
  count: number
}

/**
 * The accounts by subscription status: the statuses the user list's filter
 * offers in its order, then any other the relay counted, by name. A status
 * no account has is left out.
 */
export function statusCounts(statuses: Record<string, number>): StatusCount[] {
  const offered = statusFilters.map((s) => s.value)
  const others = Object.keys(statuses)
    .filter((s) => !offered.includes(s))
    .sort()
  return [...offered, ...others]
    .filter((status) => (statuses[status] ?? 0) > 0)
    .map((status) => ({
      status,
      label: statusFilters.find((s) => s.value === status)?.label ?? statusLabel(status),
      count: statuses[status],
    }))
}

/** The share of the disk in use, from 0 to 100; null when the relay couldn't read the disk. */
export function diskUsedPercent(storage: Overview['storage']): number | null {
  const total = storage.disk_total_bytes
  const free = storage.disk_free_bytes
  if (total === undefined || free === undefined || total <= 0) return null
  return ((total - free) / total) * 100
}
