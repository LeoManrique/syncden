import { client } from '../api/client'
import { isVersionMismatch } from '../api/shape'
import { logError, logWarn } from '../log'
import type { DaemonPhase, VersionMismatch } from '../api/host'

// The host's daemon phase, the outermost gate of the app root: the shell waits
// on `starting`, runs on `ready`, and offers a Retry on `unavailable`.
class DaemonStore {
  phase = $state.raw<DaemonPhase>({ phase: 'starting' })
  // Set when the daemon answering the event stream is not this build's.
  // Never cleared: only a relaunch resolves it.
  mismatch = $state.raw<VersionMismatch | null>(null)
  // A relaunch is starting: its buttons are inert meanwhile.
  relaunching = $state(false)

  get isReady(): boolean {
    return this.phase.phase === 'ready'
  }

  listen() {
    // A payload this build cannot read is logged and ignored.
    client.subscribe('daemon:version-mismatch', (payload: unknown) => {
      if (isVersionMismatch(payload)) this.mismatch = payload
      else logWarn('daemon.daemon:version-mismatch payload shape', payload)
    })
  }

  // Reads back a mismatch the host latched before this listener was live.
  async prime() {
    try {
      const mismatch = await client.getVersionMismatch()
      if (mismatch) this.mismatch = mismatch
    } catch (err) {
      logWarn('daemon.prime', err)
    }
  }

  // Relaunch: the host exits and starts the same bundle. A rejection leaves
  // the app running with the buttons usable again.
  async relaunch() {
    if (this.relaunching) return
    this.relaunching = true
    try {
      await client.relaunch()
    } catch (err) {
      logError('daemon.relaunch', err)
      this.relaunching = false
    }
  }

  // Waits for the launch attempt to settle.
  async settle() {
    this.phase = await this.#ask(() => client.awaitDaemon())
  }

  // Re-runs the service attempt; the card shows "starting" meanwhile.
  async retry() {
    this.phase = { phase: 'starting' }
    this.phase = await this.#ask(() => client.retryDaemon())
  }

  // A rejected host call (the webview cannot even reach its own host) is an
  // unavailable verdict with that reason, never an unhandled rejection.
  async #ask(call: () => Promise<DaemonPhase>): Promise<DaemonPhase> {
    try {
      return await call()
    } catch (err) {
      return { phase: 'unavailable', detail: String(err) }
    }
  }
}

export const daemonStore = new DaemonStore()
