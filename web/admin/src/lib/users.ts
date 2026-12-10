import { queryString, type ConsoleUser, type UserQuery, type UserSort } from './api.ts'
import { formatDay } from './dates.ts'

// How the Users pages read accounts: the list's filters as the address
// keeps them, a subscription's status, and where an account's plan comes
// from.

/** Which overrides the list keeps: any account, those with one, those whose override ends within 7 days. */
export type OverrideFilter = '' | '1' | 'ending'

/** The user list's filters, as the page's address keeps them. */
export interface UserFilterValues {
  /** Words of an email or a name. */
  q: string
  /** A plan id, the plan in force. */
  plan: string
  /** A Stripe status, or `none` for accounts that never subscribed. */
  status: string
  override: OverrideFilter
  /** Only the accounts that joined, or were last active, within this many days; 0 filters nothing. */
  joined: number
  active: number
  /** "" is newest first. */
  sort: UserSort | ''
  /** From 1. */
  page: number
}

export const noUserFilters: UserFilterValues = { q: '', plan: '', status: '', override: '', joined: 0, active: 0, sort: '', page: 1 }

// The orders besides the default, newest first; `joined` names that default,
// so it reads as "".
const SORTS: UserSort[] = ['active', 'storage']

const OVERRIDES: OverrideFilter[] = ['1', 'ending']

/** The most days a joined or active filter spans, as the relay takes them. */
export const MAX_FILTER_DAYS = 3650

/** The override filters, in the order the filter offers them. */
export const overrideFilters: { value: OverrideFilter; label: string }[] = [
  { value: '1', label: 'Has an override' },
  { value: 'ending', label: 'Ending within 7 days' },
]

/** The day spans the Joined and Active filters offer. */
export const joinedFilters = [7, 30]
export const activeFilters = [1, 7]

/** A day span in words: "In the last 24 hours", "In the last 7 days". */
export function daysLabel(days: number): string {
  return days === 1 ? 'In the last 24 hours' : `In the last ${days} days`
}

/** The filters in an address's query; anything that is not one filters nothing. */
export function userFiltersFrom(params: Pick<URLSearchParams, 'get'>): UserFilterValues {
  const sort = params.get('sort') ?? ''
  const override = params.get('override') ?? ''
  const page = Number(params.get('page') ?? '1')
  return {
    q: params.get('q') ?? '',
    plan: params.get('plan') ?? '',
    status: params.get('status') ?? '',
    override: OVERRIDES.includes(override as OverrideFilter) ? (override as OverrideFilter) : '',
    joined: daysFrom(params.get('joined')),
    active: daysFrom(params.get('active')),
    sort: SORTS.includes(sort as UserSort) ? (sort as UserSort) : '',
    page: Number.isInteger(page) && page >= 1 ? page : 1,
  }
}

// A day span from the address, or 0 when it is not one the relay takes.
function daysFrom(raw: string | null): number {
  const days = Number(raw ?? '')
  return Number.isInteger(days) && days >= 1 && days <= MAX_FILTER_DAYS ? days : 0
}

/** The relay's query for the filters. */
export function userQueryFor(values: UserFilterValues): UserQuery {
  return {
    q: values.q,
    plan: values.plan,
    status: values.status,
    override: values.override,
    joined: values.joined || undefined,
    active: values.active || undefined,
    sort: values.sort,
    page: values.page > 1 ? values.page : undefined,
  }
}

/** The address query that keeps the filters set, or "" when none is. */
export function userSearchFor(values: UserFilterValues): string {
  return queryString(userQueryFor(values))
}

/** Whether any filter narrows the list (the sort and the page do not). */
export function isUserFiltered(values: UserFilterValues): boolean {
  return values.q !== '' || values.plan !== '' || values.status !== '' || values.override !== '' || values.joined > 0 || values.active > 0
}

/** The address of the user list narrowed to `filters`, the rest unset. */
export function usersSearch(filters: Partial<UserFilterValues>): string {
  return userSearchFor({ ...noUserFilters, ...filters })
}

/** The statuses the list filters by, in the order the filter offers them. */
export const statusFilters: { value: string; label: string }[] = [
  { value: 'none', label: 'Never subscribed' },
  { value: 'trialing', label: 'Trial' },
  { value: 'active', label: 'Active' },
  { value: 'past_due', label: 'Past due' },
  { value: 'unpaid', label: 'Unpaid' },
  { value: 'canceled', label: 'Canceled' },
]

const STATUS_LABELS: Record<string, string> = {
  '': 'No subscription',
  trialing: 'Trial',
  active: 'Active',
  past_due: 'Past due',
  unpaid: 'Unpaid',
  canceled: 'Canceled',
  incomplete: 'Incomplete',
  incomplete_expired: 'Expired',
  paused: 'Paused',
}

/** A subscription's Stripe status in words; a status this console does not know reads as sent. */
export function statusLabel(status: string): string {
  return STATUS_LABELS[status] ?? status
}

/** The badge a status wears: paying is good, a failed payment is an error, anything else neutral. */
export function statusBadge(status: string): string {
  if (status === 'active' || status === 'trialing') return 'badge-success'
  if (status === 'past_due' || status === 'unpaid') return 'badge-error'
  return 'badge-neutral'
}

/** Where the account's plan in force comes from, in a sentence. */
export function planSourceLine(user: ConsoleUser, locale: string): string {
  switch (user.plan_source) {
    case 'override': {
      const o = user.override
      if (!o) return 'An operator’s override.'
      const until = o.until ? `until ${formatDay(o.until, locale)}` : 'with no end'
      return `An override by ${o.by || 'an operator'}, ${until}, over ${user.subscription_plan.name}.`
    }
    case 'free':
      return 'Free: the account has no subscription.'
    case 'stripe':
      return 'Its Stripe subscription.'
  }
}

/** The subscription's dates and flags, each as a short line. */
export function billingLines(user: ConsoleUser, locale: string): string[] {
  const b = user.billing
  const lines: string[] = []
  if (b.trial_end && b.status === 'trialing') lines.push(`Trial ends ${formatDay(b.trial_end, locale)}`)
  if (b.cancel_at) lines.push(`Ends ${formatDay(b.cancel_at, locale)}, set to cancel`)
  else if (b.current_period_end && b.status !== 'canceled') lines.push(`Renews ${formatDay(b.current_period_end, locale)}`)
  if (b.currency) lines.push(`Billed in ${b.currency.toUpperCase()}`)
  lines.push(b.has_used_trial ? 'Trial used' : 'Trial not used')
  return lines
}
