import { queryString, type AuditEntry, type AuditQuery } from './api.ts'
import { localMidnight } from './dates.ts'

// How the Audit log reads its entries.

/** The actions the relay records, each as the log names it. */
export const auditActions: Record<string, string> = {
  sign_in: 'Signed in',
  sign_out: 'Signed out',
  sign_in_refused: 'Sign-in refused',
  access_refused: 'Session refused',
  signed_out_everywhere: 'Signed out everywhere',
  account_deleted: 'Account deleted',
  plan_create: 'Plan created',
  plan_update: 'Plan changed',
  plan_retire: 'Plan retired',
  plan_reorder: 'Plans reordered',
  price_add: 'Price added',
  price_update: 'Price changed',
  price_delete: 'Price deleted',
  plan_override_set: 'Plan overridden',
  plan_override_clear: 'Override cleared',
  plan_override_ended: 'Override ended',
  user_resync: 'Re-synced from Stripe',
  stripe_sync: 'Plans synced to Stripe',
  reconcile_run: 'Reconcile started',
  reconcile_fix: 'Corrected from Stripe',
  webhook_payload_view: 'Webhook payload opened',
  user_stored_files_view: 'Stored files read',
  user_deliveries_view: 'Deliveries read',
  user_manifest_view: 'Folder manifest read',
  user_device_remove: 'Device removed',
  user_sign_out_everywhere: 'Account signed out everywhere',
  user_delete: 'Account deleted',
  folder_emptied: 'Folder emptied',
}

/** What an entry says happened; an action this console does not know reads as "Other action", its key under Details. */
export function actionOf(entry: AuditEntry): string {
  return auditActions[entry.action] ?? 'Other action'
}

/** Whether the console names entry's action, so Details need not show its key. */
export function isKnownAction(entry: AuditEntry): boolean {
  return Object.hasOwn(auditActions, entry.action)
}

/** The actor id of an entry the relay made on its own (the hourly cleanup, the daily reconcile). */
const RELAY_ACTOR = 'relay'

/** Who made the entry: an account's email, or the relay itself. */
export function actorOf(entry: AuditEntry): string {
  if (entry.actor_id === RELAY_ACTOR) return 'Syncden, on its own'
  return entry.actor_email || 'Unknown account'
}

/** Why a refusal or one of the relay's own changes was made, under its action; "" for anything else. */
export function reasonOf(entry: AuditEntry): string {
  switch (entry.action) {
    case 'sign_in_refused':
      return 'This Google account is not an operator.'
    case 'access_refused':
      return 'The account is no longer an operator, so its session ended.'
    case 'signed_out_everywhere':
      return entry.actor_id === entry.target_user_id
        ? 'The account signed itself out everywhere, which ended its console sessions too.'
        : 'An operator signed the account out everywhere, which ended its console sessions too.'
    case 'account_deleted':
      return 'The account was deleted by its owner from the dashboard.'
    case 'plan_override_ended':
      return 'Its end passed, so the relay cleared it.'
    case 'reconcile_fix':
      return 'The reconcile found the subscription out of step with Stripe and corrected it.'
    case 'folder_emptied':
      return 'No device synced the folder for 7 days, so the relay deleted what it stored of it.'
    default:
      return ''
  }
}

/** The Audit log's filters, as the page's address keeps them. */
export interface AuditFilterValues {
  action: string
  /** An account's email. */
  actor: string
  /** The id of the account the entries are about (a user page's link). */
  target_user: string
  /** `YYYY-MM-DD` days, or "" for an open side. */
  from: string
  to: string
}

export const auditFilterKeys = ['action', 'actor', 'target_user', 'from', 'to'] as const

export const noAuditFilters: AuditFilterValues = { action: '', actor: '', target_user: '', from: '', to: '' }

/** The filters in an address's query; a missing one, or a day that is not a real date, filters nothing. */
export function filtersFrom(params: Pick<URLSearchParams, 'get'>): AuditFilterValues {
  const values = { ...noAuditFilters }
  for (const key of auditFilterKeys) values[key] = params.get(key) ?? ''
  if (!localMidnight(values.from)) values.from = ''
  if (!localMidnight(values.to)) values.to = ''
  return values
}

/** The address query that keeps the filters set, or "" when none is. */
export function searchFor(values: AuditFilterValues): string {
  return queryString(values)
}

export function isFiltered(values: AuditFilterValues): boolean {
  return auditFilterKeys.some((key) => values[key] !== '')
}

/** The relay's query for the filters' first page. */
export function queryFor(values: AuditFilterValues): AuditQuery {
  return { action: values.action, actor: values.actor, target_user: values.target_user, ...dayRange(values.from, values.to) }
}

/**
 * The instants a date filter's days span, in the reader's time zone: from
 * the start of `fromDay`, to the start of the day after `toDay`. Each is a
 * `YYYY-MM-DD` day or "", which leaves its side open.
 */
export function dayRange(fromDay: string, toDay: string): { from?: string; to?: string } {
  const range: { from?: string; to?: string } = {}
  const from = startOf(fromDay, 0)
  const to = startOf(toDay, 1)
  if (from) range.from = from
  if (to) range.to = to
  return range
}

// The start of `day` plus `days`, in the local time zone, as RFC 3339; null
// for "" or a day that is not a real date.
function startOf(day: string, days: number): string | null {
  const start = localMidnight(day)
  if (!start) return null
  start.setDate(start.getDate() + days)
  return start.toISOString()
}
