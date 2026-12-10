// One load at a time, for the list stores that reload on every push event.
//
// A request that arrives while a load is in flight is folded into a single
// trailing run (a foreground request wins over a silent one), so loads never
// overlap. A runner reports failure through its store's flags; a throw is
// logged and does not stop the chain.
import { logWarn } from '../log'

export class ReloadChain {
  #inFlight: Promise<void> | null = null
  #trailing: { silent: boolean } | null = null

  constructor(private readonly run: (silent: boolean) => Promise<void>) {}

  // Resolves once the chain is idle again, so a caller that awaits it sees
  // its own request applied (possibly by the trailing run).
  request(silent: boolean): Promise<void> {
    if (this.#inFlight) {
      this.#trailing = { silent: silent && (this.#trailing?.silent ?? true) }
      return this.#inFlight
    }
    this.#inFlight = this.#drain(silent)
    return this.#inFlight
  }

  async #drain(silent: boolean): Promise<void> {
    let current = silent
    try {
      for (;;) {
        try {
          await this.run(current)
        } catch (err) {
          logWarn('reloadChain.run', err)
        }
        const next = this.#trailing
        if (!next) break
        this.#trailing = null
        current = next.silent
      }
    } finally {
      this.#inFlight = null
    }
  }
}
