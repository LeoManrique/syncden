import type { Device, FolderStorage, FolderSummary, RecentChange } from '@syncden/ui/account/types.ts'
import { ApiError, createRequest } from '@syncden/ui/web/http.ts'
import type { PlanOffer } from '@syncden/ui/web/plans.ts'
import type { Person } from '@syncden/ui/web/person.ts'

// The relay's dashboard API (@syncden/ui/web/http.ts sends the calls).

export { ApiError }
export type { ChangeKind, Device, FolderStorage, FolderSummary, RecentChange } from '@syncden/ui/account/types.ts'
export type { PlanOffer } from '@syncden/ui/web/plans.ts'

/** The signed-in person, as the relay knows them from their Google sign-in. */
export interface User extends Person {
  id: string
}

/** The plan with the limits the relay enforces. `max_file_size` 0 is none. */
export interface Plan {
  id: string
  name: string
  /** The subscription's Stripe status, "" when the account never subscribed. */
  status: string
  current_period_end?: string
  storage_bytes: number
  max_devices: number
  max_file_size: number
}

/** Everything Home shows. */
export interface Home {
  plan: Plan
  storage: { used_bytes: number; folders: FolderStorage[] }
  devices: Device[]
  recent_changes: RecentChange[]
}

/** The Folders page: every folder, the account's usage and its devices. */
export interface Folders {
  used_bytes: number
  folders: FolderSummary[]
  /** Each names the folders it syncs. */
  devices: Device[]
}

/** One folder's page. */
export interface FolderDetail {
  folder: FolderSummary
  /** The account's usage, which the folder is a share of. */
  used_bytes: number
  /** The devices that sync it. */
  devices: Device[]
  recent_changes: RecentChange[]
}

/**
 * The plan and its usage, as the relay enforces them (`/billing/me`, which
 * the apps read too). Times are Unix seconds and absent when unset.
 */
export interface BillingMe {
  plan_id: string
  plan_name: string
  /** The subscription's Stripe status; absent when the account never subscribed. */
  subscription_status?: string
  current_period_end?: number
  /** When the subscription ends, while it is set to end. */
  cancel_at?: number
  /** When the trial ends, while the subscription is in one. */
  trial_end?: number
  has_used_trial: boolean
  /** Whether Stripe knows the account (it opened Checkout once), which the portal needs. */
  has_stripe_customer: boolean
  /** Whether a subscription is linked, which changing or canceling the plan act on. */
  has_subscription: boolean
  /** The currency the subscription bills in, the only one its plan can change to. */
  currency?: string
  storage_bytes_used: number
  storage_bytes_quota: number
  devices_used: number
  devices_quota: number
  /** 0 is no limit. */
  max_file_size: number
}

/**
 * Where the Stripe portal opens: its home (the invoices), or straight into
 * one task. Each returns to the Plan & billing page.
 */
export type PortalFlow = '' | 'payment_method' | 'change_plan' | 'cancel'

/** The relay's sign-in settings; the dashboard reads only its Google client. */
interface AuthConfig {
  google_client_id: string
}

// Called on any 401: the session ended (it expired, or was signed out
// elsewhere). The session store sets it, which keeps this module free of
// state.
let sessionEnded: () => void = () => {}

export function onSessionEnded(handler: () => void): void {
  sessionEnded = handler
}

const request = createRequest((status) => {
  if (status === 401) sessionEnded()
})

export const api = {
  authConfig: () => request<AuthConfig>('GET', '/api/v1/auth/config'),
  signIn: (idToken: string) => request<User>('POST', '/api/v1/dashboard/auth/login', { id_token: idToken }),
  me: () => request<User>('GET', '/api/v1/dashboard/auth/me'),
  signOut: () => request<unknown>('POST', '/api/v1/dashboard/auth/logout'),
  /** Signs out every device and ends every web session, this one included. Needs a recent sign-in. */
  signOutEverywhere: () => request<unknown>('POST', '/api/v1/dashboard/account/sign-out-everywhere'),
  /** Deletes the account, confirmed by its email typed again. Needs a recent sign-in. */
  deleteAccount: (email: string) => request<void>('POST', '/api/v1/dashboard/account/delete', { email }),
  home: () => request<Home>('GET', '/api/v1/dashboard/home'),
  folders: () => request<Folders>('GET', '/api/v1/dashboard/folders'),
  folder: (folderId: string) => request<FolderDetail>('GET', `/api/v1/dashboard/folders/${encodeURIComponent(folderId)}`),
  devices: async () => (await request<{ devices: Device[] }>('GET', '/api/v1/devices')).devices,
  removeDevice: (deviceId: string) => request<void>('DELETE', `/api/v1/devices/${encodeURIComponent(deviceId)}`),
  billingMe: () => request<BillingMe>('GET', '/api/v1/billing/me'),
  plans: async () => (await request<{ plans: PlanOffer[] }>('GET', '/api/v1/billing/plans')).plans,
  /** Opens a Stripe Checkout for the plan, and returns its page. */
  checkout: async (planId: string, currency: string) =>
    (await request<{ url: string }>('POST', '/api/v1/billing/checkout', { plan_id: planId, currency })).url,
  /** Opens the Stripe portal at `flow`, and returns its page. */
  portal: async (flow: PortalFlow) => (await request<{ url: string }>('POST', '/api/v1/billing/portal', { flow })).url,
}
