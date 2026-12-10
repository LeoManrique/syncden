import { ContractPolicy } from '../contract/policy'

// The one shared clock every time-ago label reads, ticking every contract
// `TICK_INTERVAL`. An app calls `init()` once at start.

class TickStore {
  now = $state(Date.now())
  private started = false

  init() {
    if (this.started) return
    this.started = true
    setInterval(() => {
      this.now = Date.now()
    }, ContractPolicy.tickIntervalMs)
  }
}

export const tickStore = new TickStore()
