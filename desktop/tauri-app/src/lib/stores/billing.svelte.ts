import { untrack } from 'svelte'
import { client } from '../api/client'
import { logWarn } from '../log'
import { ContractPolicy } from '@syncden/ui/contract/policy'
import { relayStore } from './relay.svelte'
import { windowStore } from './window.svelte'
import type { BillingMeResponse } from '@syncden/ui/contract/types'

// The account's plan and usage. Plans are compared, bought and managed on the
// web dashboard; this store only reads.
class BillingStore {
  me = $state<BillingMeResponse | null>(null)
  loading = $state(true)
  error = $state<string | null>(null)
  #timer: number | null = null
  #inFlight: Promise<void> | null = null
  // Bumped by `#forget()`: a response from before it belongs to the account
  // that was signed out and must not land.
  #epoch = 0

  get storagePercent(): number {
    if (!this.me || this.me.storage_bytes_quota <= 0) return 0
    return Math.min(100, (this.me.storage_bytes_used / this.me.storage_bytes_quota) * 100)
  }

  get devicesPercent(): number {
    if (!this.me || this.me.devices_quota <= 0) return 0
    return Math.min(100, (this.me.devices_used / this.me.devices_quota) * 100)
  }

  get storageWarning(): boolean {
    return this.storagePercent >= ContractPolicy.storageWarningPercent
  }

  get isPaid(): boolean {
    const id = this.me?.plan_id
    return !!id && id !== 'free'
  }

  // Days remaining until `current_period_end`, for the trial countdown.
  // Returns null if not trialing or no period end.
  get trialDaysLeft(): number | null {
    if (this.me?.subscription_status !== 'trialing') return null
    if (!this.me.current_period_end) return null
    const ms = this.me.current_period_end * 1000 - Date.now()
    if (ms <= 0) return 0
    return Math.ceil(ms / (24 * 60 * 60 * 1000))
  }

  refresh(): Promise<void> {
    const run = this.#fetch().finally(() => {
      if (this.#inFlight === run) this.#inFlight = null
    })
    this.#inFlight = run
    return run
  }

  async #fetch(): Promise<void> {
    const epoch = this.#epoch
    try {
      const me = await client.getBillingMe()
      if (epoch !== this.#epoch) return
      this.me = me
      this.error = null
    } catch (err) {
      logWarn('billing.refresh', err)
      if (epoch === this.#epoch) this.error = String(err)
    } finally {
      if (epoch === this.#epoch) this.loading = false
    }
  }

  listen() {
    // The window coming back to the front is the moment a plan change made on
    // the web dashboard lands; the next tick is not worth waiting for.
    windowStore.onFocus(() => this.#pollTick())
  }

  // Billing has no event channel, so this store polls while the window is
  // visible and the user is signed in, refreshing as soon as both hold.
  prime() {
    $effect.root(() => {
      $effect(() => {
        const signedIn = relayStore.status?.authenticated === true
        const eligible = signedIn && windowStore.visible
        // Sign-in and visibility are this effect's only dependencies: the
        // actions below write (and `refresh` reads) other state of this store,
        // none of which may re-run it.
        untrack(() => {
          if (!signedIn) this.#forget()
          this.#setPolling(eligible)
        })
      })
    })
  }

  #setPolling(on: boolean) {
    if (on && this.#timer === null) {
      void this.refresh()
      this.#timer = window.setInterval(() => this.#pollTick(), ContractPolicy.billingPollIntervalMs)
    } else if (!on && this.#timer !== null) {
      window.clearInterval(this.#timer)
      this.#timer = null
    }
  }

  // A tick never stacks a second request on one in flight, and never runs
  // while the poll is paused.
  #pollTick() {
    if (this.#timer !== null && this.#inFlight === null) void this.refresh()
  }

  // Drops the signed-out account's billing, including any response still in
  // flight.
  #forget() {
    this.#epoch++
    this.me = null
    this.error = null
    this.loading = true
  }
}

export const billingStore = new BillingStore()
