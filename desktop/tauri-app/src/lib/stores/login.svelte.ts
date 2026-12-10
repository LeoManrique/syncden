import { client, daemonError, ERR_REQUEST_TIMED_OUT, userDetail } from '../api/client'
import { isLoginStartedInfo } from '../api/shape'
import { logWarn } from '../log'
import { relayStore } from './relay.svelte'
import type { DeviceLimitDetail } from '@syncden/ui/contract/types'

// Where the sign-in flow stands: `idle` (the card offers the Google button),
// `starting` (the blocking `login` is out), `browser` (`auth:login-started`
// arrived and the daemon waits on its loopback redirect).
export type LoginPhase = 'idle' | 'starting' | 'browser'

// The sign-in card's copy.
export const loginCopy = {
  inProgress: 'A sign-in is already in progress. Finish it in your browser, or cancel it and try again.',
  timedOut: 'Sign-in timed out. Try again.',
  failed: (detail: string) => `Sign-in failed: ${detail}`,
  cancelFailed: (detail: string) => `Couldn't cancel: ${detail}`,
  dashboardFailed: (detail: string) => `Couldn't open dashboard: ${detail}`,
}

// The prefix of the daemon's own login timeout message (`OAuthError::Timeout`),
// shown like the client's deadline.
const DAEMON_TIMEOUT_PREFIX = 'login timed out'

// Maps a sign-in failure to copy: a 409 is another attempt in flight, either
// timeout reads the same, and anything else reads `userDetail`.
export function loginFailure(err: unknown): string {
  if (String(err) === ERR_REQUEST_TIMED_OUT) return loginCopy.timedOut
  const daemon = daemonError(err)
  if (daemon?.status === 409) return loginCopy.inProgress
  if (daemon?.message.startsWith(DAEMON_TIMEOUT_PREFIX)) return loginCopy.timedOut
  return loginCopy.failed(userDetail(err))
}

// The sign-in flow: one blocking `login` call whose browser step the daemon
// announces over the stream, a Cancel that ends it, and the card's copy.
class LoginStore {
  phase = $state<LoginPhase>('idle')
  // The authorization URL from `auth:login-started`, the "didn't open?"
  // fallback; set with `browser`, cleared when the call comes back.
  authUrl = $state<string | null>(null)
  // A cancel request is out (its button disables); cleared when the blocking
  // call comes back, or when the cancel itself failed.
  cancelling = $state(false)
  error = $state<string | null>(null)
  deviceLimit = $state<DeviceLimitDetail | null>(null)

  get inFlight() {
    return this.phase !== 'idle'
  }

  listen() {
    // Only an attempt this client is awaiting moves to the browser step. A
    // payload this build cannot read is logged and does not advance the card.
    client.subscribe('auth:login-started', (started: unknown) => {
      if (this.phase !== 'starting') return
      if (!isLoginStartedInfo(started)) {
        logWarn('login.auth:login-started payload shape', started)
        return
      }
      this.authUrl = started.auth_url
      this.phase = 'browser'
    })
  }

  // The blocking sign-in, held open by the daemon for the browser callback.
  // It ends signed in, at the device cap, cancelled, or failed; the card then
  // returns to idle.
  async login() {
    if (this.inFlight) return
    this.phase = 'starting'
    this.error = null
    this.deviceLimit = null
    try {
      const result = await client.login()
      this.leaveBrowserStep()
      if (result.device_limit) {
        this.deviceLimit = result.device_limit
      } else if (result.cancelled) {
        // The daemon did cancel, so a failed cancel's message is stale.
        this.error = null
      } else {
        await relayStore.refresh()
      }
    } catch (err) {
      this.leaveBrowserStep()
      logWarn('login.login', err)
      this.error = loginFailure(err)
    } finally {
      this.phase = 'idle'
    }
  }

  // Leaves the browser step as soon as the call returns, so its link and
  // Cancel do not outlive it during the relay re-read.
  private leaveBrowserStep() {
    this.phase = 'starting'
    this.authUrl = null
    this.cancelling = false
  }

  // Ends the browser step: the blocking call comes back `cancelled`, which is
  // what returns the card to idle.
  async cancel() {
    if (this.phase !== 'browser' || this.cancelling) return
    this.cancelling = true
    try {
      await client.cancelLogin()
    } catch (err) {
      logWarn('login.cancel', err)
      this.cancelling = false
      this.error = loginCopy.cancelFailed(String(err))
    }
  }

  // "Manage devices" at the device limit: opens the dashboard's Devices page;
  // a refused open is shown on the card.
  async manageDevices() {
    try {
      await client.openWebDashboard('devices')
    } catch (err) {
      logWarn('login.manageDevices', err)
      this.error = loginCopy.dashboardFailed(String(err))
    }
  }
}

export const loginStore = new LoginStore()
