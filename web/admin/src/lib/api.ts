import type { Device, FolderStorage, FolderSummary, RecentChange } from '@syncden/ui/account/types.ts'
import { createRequest } from '@syncden/ui/web/http.ts'
import type { PlanPrice } from '@syncden/ui/web/money.ts'
import type { Person } from '@syncden/ui/web/person.ts'

// The relay's console API, on the console's own host
// (@syncden/ui/web/http.ts sends the calls). Without an operator's session
// every /api/v1/admin route answers a plain 404, as a route that does not
// exist, so a 404 is also how a session that ended reads.

/** The signed-in operator. */
export interface Operator extends Person {
  id: string
  /** When their Google sign-in was, RFC 3339. */
  signed_in_at: string
}

/** One entry of the audit log. */
export interface AuditEntry {
  id: number
  at: string
  actor_id: string
  actor_email: string
  action: string
  target_type?: string
  target_id?: string
  target_user_id?: string
  /** The target's state around a change. */
  before?: unknown
  after?: unknown
  ip: string
  request_id: string
}

/** A page of the audit log, newest first. */
export interface AuditPage {
  entries: AuditEntry[]
  /** The cursor of the next page, 0 after the last. */
  next_before: number
}

/** What a page of the audit log is narrowed to; an empty field filters nothing. */
export interface AuditQuery {
  actor?: string
  action?: string
  target_user?: string
  /** RFC 3339 instants: from included, to not. */
  from?: string
  to?: string
  /** The cursor of the page to load; unset for the first. */
  before?: number
}

/** What an operator sets of a plan, in bytes, counts and days. `max_file_size` 0 is no limit. */
export interface PlanFields {
  name: string
  description: string
  storage_bytes: number
  max_devices: number
  max_file_size: number
  max_versions: number
  trial_days: number
  /** Whether people can buy it. */
  listed: boolean
}

/** A price entry's phase: ended by a later one, in force, or not begun. */
export type PricePhase = 'past' | 'current' | 'future'

/** The state of an entry's Stripe price: none yet (billing is off), made, or archived. */
export type StripePriceState = 'missing' | 'created' | 'archived'

/** One entry of a plan's price timeline: a monthly amount from its start until the next entry's. */
export interface ConsolePrice extends PlanPrice {
  id: number
  starts_at: string
  phase: PricePhase
  stripe: StripePriceState
  stripe_price_id?: string
  /** How many subscriptions pay it. */
  subscribers: number
}

/** A plan as the console shows it. */
export interface ConsolePlan extends PlanFields {
  id: string
  retired: boolean
  free: boolean
  sort_order: number
  /** The limits in force, which the relay's caps can lower. */
  enforced_storage_bytes: number
  enforced_max_file_size: number
  /** The accounts on it, and those among them that pay for it. */
  users: number
  subscribers: number
  prices: ConsolePrice[]
}

/** What every plan page needs beside its plans. Caps of 0 are none. */
export interface PlanCatalog {
  /** The currencies a plan can be priced in. */
  currencies: string[]
  /** Whether the relay sells through Stripe. */
  billing: boolean
  storage_cap: number
  file_size_cap: number
}

export interface PlansAnswer extends PlanCatalog {
  plans: ConsolePlan[]
}

export interface PlanAnswer extends PlanCatalog {
  plan: ConsolePlan
}

/** The limits a plan change proposes, as the impact query takes them. */
export type PlanLimits = Pick<PlanFields, 'storage_bytes' | 'max_devices' | 'max_file_size' | 'max_versions'>

/** The accounts on a plan, and how many would be over each proposed limit. */
export interface PlanImpact {
  users: number
  over_storage: number
  over_devices: number
  over_file_size: number
  over_versions: number
}

/** A price entry to add or edit: a monthly amount in cents, from an RFC 3339 instant, or from now when "". */
export interface PriceEntry {
  currency: string
  amount_cents: number
  starts_at: string
}

/** A plan, by id and name. */
export interface PlanRef {
  id: string
  name: string
}

/** One account of the user list. */
export interface UserRow extends Person {
  id: string
  plan: PlanRef
  /** Whether the plan is an operator's override. */
  overridden: boolean
  /** The subscription's Stripe status, "" for none. */
  status: string
  used_bytes: number
  storage_bytes: number
  devices: number
  last_active?: string
  joined: string
}

/** A page of the user list, with how many accounts match in all. */
export interface UsersPage {
  users: UserRow[]
  total: number
  /** From 1. */
  page: number
  page_size: number
}

/** How the user list is sorted: newest first, most recently active first, or largest first. */
export type UserSort = 'joined' | 'active' | 'storage'

/** What a page of the user list is narrowed to; an empty field filters nothing. */
export interface UserQuery {
  q?: string
  plan?: string
  status?: string
  /** `1` for the accounts with an override, `ending` for those whose override ends within 7 days. */
  override?: string
  /** Only the accounts that joined, or were active, within this many days. */
  joined?: number
  active?: number
  sort?: UserSort | ''
  page?: number
}

/** Where an account's plan in force comes from. */
export type PlanSource = 'stripe' | 'free' | 'override'

/** An operator's plan override. */
export interface PlanOverride {
  plan: PlanRef
  reason: string
  /** When it ends; absent for no end. */
  until?: string
  /** The operator who set it, by email. */
  by: string
  at?: string
}

/** An account's subscription as Stripe reports it, with links to it in Stripe's dashboard. */
export interface UserBilling {
  /** "" for none. */
  status: string
  current_period_end?: string
  cancel_at?: string
  trial_end?: string
  has_used_trial: boolean
  currency?: string
  customer_id?: string
  subscription_id?: string
  customer_url?: string
  subscription_url?: string
  /** The Stripe key's mode (`test`, `live`), "" with billing off. */
  mode: string
}

/** What an account uses against the limits in force. `max_file_size` 0 is no limit. */
export interface UserUsage {
  used_bytes: number
  storage_bytes: number
  devices: number
  max_devices: number
  max_file_size: number
  folders: FolderStorage[]
}

/** One account's page. */
export interface ConsoleUser extends Person {
  id: string
  joined: string
  last_active?: string
  last_sign_in: string
  /** The plan in force, and where it comes from. */
  plan: PlanRef
  plan_source: PlanSource
  /** The plan the subscription gives, which an override stands over. */
  subscription_plan: PlanRef
  override?: PlanOverride
  billing: UserBilling
  usage: UserUsage
  devices: Device[]
  folders: FolderSummary[]
  recent_changes: RecentChange[]
}

/** Why a stored file is kept, as the storage split reads it: a live file's content now, an older version of one, a deleted file's version, or named by nothing (the hourly sweep deletes it). */
export type StorageClass = 'current' | 'older' | 'deleted' | 'cleanup'

/** One file the relay stores for an account. */
export interface StoredFile {
  file_id: string
  folder_id: string
  file_path: string
  file_hash: string
  file_size: number
  uploaded_at: string
  /** The device that sent it, removed or not; "" once nothing names it. */
  uploader_device_id: string
  uploader_hostname: string
  /** How many devices have started fetching it. */
  downloads: number
  class: StorageClass
}

/** A page of an account's stored files, largest first. */
export interface StoredFilesPage {
  files: StoredFile[]
  /** Asks for the next page, "" after the last. */
  next_cursor: string
}

/** One of an account's files a device of it started fetching, at `at` (its first request for the file). */
export interface Delivery {
  id: number
  at: string
  file_id: string
  folder_id: string
  file_path: string
  file_size: number
  device_id: string
  hostname: string
}

/** A page of an account's deliveries, newest first. */
export interface DeliveriesPage {
  deliveries: Delivery[]
  /** Asks for the next page, 0 after the last. */
  next_before: number
}

/** One row of a folder's manifest, as the apps read it. */
export interface ManifestEntry {
  file_identity_id: string
  file_path: string
  file_hash: string
  file_size: number
  last_modified: string
  updated_by_device: string
  is_deleted: boolean
  is_dir: boolean
  change_seq: number
  content_seq: number
  stored_file_id?: string
}

/** A page of a folder's manifest, by path. */
export interface ManifestPage {
  folder_id: string
  files: ManifestEntry[]
  /** Asks for the next page, "" after the last. */
  next_cursor: string
}

/** An override to grant: the plan, why, and optionally until when (RFC 3339). */
export interface OverrideRequest {
  plan_id: string
  reason: string
  until: string
}

/** An account, by id and email. */
export interface AccountRef {
  id: string
  email: string
}

/**
 * What the relay did with a Stripe webhook event: changed an account,
 * needed nothing, found no account for its customer, or failed and waits for
 * Stripe's retry.
 */
export type EventOutcome = 'applied' | 'ignored' | 'no_user' | 'failed'

/** A Stripe webhook event the relay received, with links to it and its customer in Stripe. */
export interface WebhookEvent {
  /** Stripe's event id. */
  id: string
  type: string
  outcome: EventOutcome
  /** Why it was ignored, matched no account or failed, as a code. */
  reason?: string
  /** The failure as the relay logged it. */
  detail?: string
  attempts: number
  received_at: string
  last_attempt_at: string
  user?: AccountRef
  customer_id?: string
  stripe_url?: string
  customer_url?: string
}

/** A page of the webhook events, the most recently received first. */
export interface EventsPage {
  events: WebhookEvent[]
  /** The cursor of the next page, 0 after the last. */
  next_before: number
}

/** What a page of the webhook events is narrowed to; an empty field filters nothing. */
export interface EventsQuery {
  outcome?: EventOutcome | ''
  type?: string
  /** An account id. */
  user?: string
  before?: number
}

/** One event with its payload as Stripe sent it. */
export interface EventPayload {
  event: WebhookEvent
  payload: unknown
}

/** A run of the subscription reconcile. */
export interface ReconcileRun {
  id: number
  trigger: 'schedule' | 'operator'
  /** The operator who ran it, by email; absent for a scheduled run. */
  started_by?: string
  started_at: string
  /** Absent while it runs. */
  finished_at?: string
  users_checked: number
  users_changed: number
  users_failed: number
  /** Why it stopped short: `list_failed`, `timed_out` or `interrupted`. */
  error?: string
}

/** The Billing page's header: Stripe's setup, and the state of the sync and the reconcile. */
export interface BillingStatus {
  billing: boolean
  /** The Stripe key's mode (`test`, `live`). */
  mode?: string
  webhook_secret_set: boolean
  /** The address Stripe's webhook endpoint must point at. */
  webhook_url?: string
  /** The Stripe dashboard's page of webhook endpoints. */
  webhooks_url?: string
  /** The event types received, for the events' filter. */
  event_types: string[]
  syncing: boolean
  reconcile: {
    running: boolean
    last_run?: ReconcileRun
    /** When the scheduled run is due. */
    next_at?: string
  }
}

/** One thing a sync to Stripe did: a plan's product, or one of its prices. */
export interface SyncItem {
  plan: PlanRef
  kind: 'product' | 'price'
  currency?: string
  starts_at?: string
}

/** What a sync to Stripe did. `incomplete` is a sync Stripe refused part of, left for the next run. */
export interface SyncAnswer {
  created: SyncItem[]
  updated: SyncItem[]
  archived: SyncItem[]
  /** Prices archived in Stripe's dashboard, which no longer sell. */
  archived_in_stripe: SyncItem[]
  incomplete: boolean
}

/** One line of an account's timeline: a Stripe event about it, or an action on it. */
export type TimelineItem = { kind: 'event'; at: string; event: WebhookEvent } | { kind: 'action'; at: string; entry: AuditEntry }

/** The Overview: what needs attention, the counts, the storage and the links out. */
export interface Overview {
  attention: {
    /** Webhook events in the last 7 days that failed, or matched no account. */
    failed_events: number
    unmatched_events: number
    past_due: number
    /** Overrides ending within 7 days. */
    overrides_ending: number
    /** The last reconcile, when it stopped short, failed for an account or corrected one. */
    reconcile?: ReconcileRun
    disk_low: boolean
  }
  counts: {
    users: number
    new_7d: number
    new_30d: number
    active_24h: number
    devices_24h: number
    plans: { plan: PlanRef; users: number; retired: boolean }[]
    /** Accounts by subscription status; `none` for never subscribed. */
    statuses: Record<string, number>
  }
  storage: {
    used_bytes: number
    /** The disk's figures, absent when the relay can't read them. */
    disk_total_bytes?: number
    disk_free_bytes?: number
  }
  links: {
    stripe_billing?: string
    grafana?: string
  }
}

/** The console's sign-in settings: the Google client its sign-in uses. */
interface AuthConfig {
  google_client_id: string
}

// Called on any 404 from the console's API: the session may have ended. The
// session store sets it, which keeps this module free of state.
let maybeSignedOut: () => void = () => {}

export function onMaybeSignedOut(handler: () => void): void {
  maybeSignedOut = handler
}

const request = createRequest((status) => {
  if (status === 404) maybeSignedOut()
})

// The question "who is signed in" itself: its 404 is the answer, never a
// reason to ask again.
const ask = createRequest()

const plan = (id: string) => `/api/v1/admin/plans/${encodeURIComponent(id)}`
const user = (id: string) => `/api/v1/admin/users/${encodeURIComponent(id)}`

export const api = {
  authConfig: () => ask<AuthConfig>('GET', '/api/v1/auth/config'),
  /** Signs in with a Google ID token, opening a new session in place of the browser's. */
  signIn: (idToken: string) => ask<Operator>('POST', '/api/v1/auth/login', { id_token: idToken }),
  me: () => ask<Operator>('GET', '/api/v1/admin/me'),
  signOut: () => ask<unknown>('POST', '/api/v1/auth/logout'),
  audit: (query: AuditQuery) => request<AuditPage>('GET', `/api/v1/admin/audit${queryString(query)}`),

  plans: () => request<PlansAnswer>('GET', '/api/v1/admin/plans'),
  plan: (id: string) => request<PlanAnswer>('GET', plan(id)),
  createPlan: (id: string, fields: PlanFields) => request<PlanAnswer>('POST', '/api/v1/admin/plans', { id, ...fields }),
  updatePlan: (id: string, fields: PlanFields) => request<PlanAnswer>('PUT', plan(id), fields),
  /** Sets the display order: every plan's id once, first to last. */
  reorderPlans: (ids: string[]) => request<{ ids: string[] }>('PUT', '/api/v1/admin/plan-order', { ids }),
  planImpact: (id: string, limits: PlanLimits) => request<PlanImpact>('GET', `${plan(id)}/impact${queryString(limits)}`),
  retirePlan: (id: string) => request<PlanAnswer>('POST', `${plan(id)}/retire`),
  addPrice: (id: string, entry: PriceEntry) => request<PlanAnswer>('POST', `${plan(id)}/prices`, entry),
  updatePrice: (id: string, priceId: number, entry: PriceEntry) => request<PlanAnswer>('PUT', `${plan(id)}/prices/${priceId}`, entry),
  deletePrice: (id: string, priceId: number) => request<PlanAnswer>('DELETE', `${plan(id)}/prices/${priceId}`),

  users: (query: UserQuery) => request<UsersPage>('GET', `/api/v1/admin/users${queryString(query)}`),
  user: (id: string) => request<ConsoleUser>('GET', user(id)),
  setOverride: (id: string, override: OverrideRequest) => request<ConsoleUser>('PUT', `${user(id)}/plan-override`, override),
  clearOverride: (id: string) => request<ConsoleUser>('DELETE', `${user(id)}/plan-override`),
  /** Reads the account's subscription from Stripe now, and says whether that changed anything. */
  resync: (id: string) => request<{ changed: boolean }>('POST', `${user(id)}/resync`),
  /** The account's latest Stripe events and the actions on it, newest first. */
  timeline: (id: string) => request<{ items: TimelineItem[] }>('GET', `${user(id)}/timeline`),
  /** A page of the account's stored files, largest first; each page read is audited. */
  storedFiles: (id: string, query: { folder?: string; cursor?: string }) =>
    request<StoredFilesPage>('GET', `${user(id)}/stored-files${queryString(query)}`),
  /** A page of the account's deliveries, newest first; each page read is audited. */
  deliveries: (id: string, before: number | undefined) => request<DeliveriesPage>('GET', `${user(id)}/deliveries${queryString({ before })}`),
  /** A page of one of the account's folders' manifest, every row or those whose path holds `path`; each page read is audited. */
  manifest: (id: string, query: { folderId: string; path: string }, cursor: string | undefined) =>
    request<ManifestPage>(
      'GET',
      `${user(id)}/folders/${encodeURIComponent(query.folderId)}/manifest${queryString({ path: query.path || undefined, cursor })}`,
    ),
  /** Removes a device from the account, and answers its page. */
  removeDevice: (id: string, deviceId: string) => request<ConsoleUser>('DELETE', `${user(id)}/devices/${encodeURIComponent(deviceId)}`),
  /** Signs the account out everywhere, and says how many devices it signed out. */
  signOutEverywhere: (id: string) => request<{ devices_signed_out: number }>('POST', `${user(id)}/sign-out-everywhere`),
  /** Deletes the account, confirmed by its email. */
  deleteAccount: (id: string, email: string) => request<void>('POST', `${user(id)}/delete`, { email }),

  overview: () => request<Overview>('GET', '/api/v1/admin/overview'),

  billingStatus: () => request<BillingStatus>('GET', '/api/v1/admin/billing/status'),
  syncStripe: () => request<SyncAnswer>('POST', '/api/v1/admin/billing/sync'),
  /** Starts a run of the reconcile; the status says when it ends. */
  reconcile: () => request<{ run: ReconcileRun }>('POST', '/api/v1/admin/billing/reconcile'),
  events: (query: EventsQuery) => request<EventsPage>('GET', `/api/v1/admin/billing/events${queryString(query)}`),
  /** One event with its payload; each opening is audited. */
  event: (id: string) => request<EventPayload>('GET', `/api/v1/admin/billing/events/${encodeURIComponent(id)}`),
}

/** `?a=1&b=2` of the query's set fields, or "" when none is. An unset field and "" are left out; 0 is a value. */
export function queryString(query: object): string {
  const params = new URLSearchParams()
  for (const [key, value] of Object.entries(query)) {
    if (value !== undefined && value !== '') params.set(key, String(value))
  }
  const text = params.toString()
  return text === '' ? '' : `?${text}`
}
