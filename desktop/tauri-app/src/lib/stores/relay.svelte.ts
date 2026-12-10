import { client, userDetail } from '../api/client'
import { isRelayStatusInfo } from '../api/shape'
import { logError, logWarn } from '../log'
import { firstLoad } from './firstLoad'
import type { RelayStatusInfo } from '@syncden/ui/contract/types'

// The sign-out's copy.
export const signOutCopy = {
  failed: (detail: string) => `Couldn't sign out: ${detail}`,
}

class RelayStore {
  status = $state<RelayStatusInfo | null>(null)
  // Whether the first relay-status fetch has completed. Until then a missing
  // `status` does not mean signed out, and the app root keeps loading.
  loaded = $state(false)
  // A sign-out is in flight: the Sign Out button is inert meanwhile.
  signingOut = $state(false)
  // The last sign-out's failure, shown on the Account page; cleared by the
  // next attempt and whenever `authenticated` changes.
  signOutError = $state<string | null>(null)

  // Every status write lands here; a change of `authenticated` also clears the
  // last sign-out failure.
  private setStatus(status: RelayStatusInfo) {
    if (this.status?.authenticated !== status.authenticated) this.signOutError = null
    this.status = status
  }

  // A re-read that fails keeps the last-known status, so a transient failure
  // never reads as a sign-out.
  async refresh() {
    try {
      this.setStatus(await client.getRelayStatus())
    } catch (err) {
      logWarn('relay.refresh', err)
    }
  }

  listen() {
    // A payload this build cannot read is logged and the status re-pulled.
    client.subscribe('relay:status-changed', (status: unknown) => {
      if (isRelayStatusInfo(status)) {
        this.setStatus(status)
      } else {
        logWarn('relay.relay:status-changed payload shape', status)
        void this.refresh()
      }
    })
    // `auth:changed` comes paired with a `relay:status-changed`; re-pulling on
    // it too covers a dropped pair.
    client.subscribe('auth:changed', () => this.refresh())
    client.subscribe('stream:resync', () => this.refresh())
  }

  // The gating first read, retried like the config's. A read that fails for
  // good leaves `status` null, so the root shows the login screen.
  async prime() {
    try {
      this.setStatus(await firstLoad(() => client.getRelayStatus()))
    } catch (err) {
      logError('relay.prime', err)
    } finally {
      this.loaded = true
    }
  }

  // The sign-out: `logout`, then a re-read of the status. A failure is shown
  // in `signOutError` and nothing is re-read.
  async signOut() {
    if (this.signingOut) return
    this.signingOut = true
    this.signOutError = null
    try {
      await client.logout()
      await this.refresh()
    } catch (err) {
      logError('relay.signOut', err)
      this.signOutError = signOutCopy.failed(userDetail(err))
    } finally {
      this.signingOut = false
    }
  }
}

export const relayStore = new RelayStore()
