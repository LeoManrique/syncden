import { ApiError } from './http'

// A page's data, loaded from the relay: what it has and why the last load
// failed. A refusal that ends the session is not a failure of the page: the
// app's session store sends the person to sign in.

/**
 * Why a load failed: the relay was not reached, what was asked for does not
 * exist (or is not the account's), or the relay refused or failed.
 */
export type LoadFailure = 'unreachable' | 'not_found' | 'failed'

/**
 * Whether a failed call means the session ended. The dashboard's ends with a
 * 401; the console's API answers 404 without a session, so the console asks
 * its session store before reading a 404 as a missing record.
 */
export type SessionEnded = (err: unknown) => boolean | Promise<boolean>

const endedByUnauthorized: SessionEnded = (err) => err instanceof ApiError && err.status === 401

export class Loader<T> {
  data = $state<T | null>(null)
  failure = $state<LoadFailure | null>(null)

  readonly #fetch: () => Promise<T>
  readonly #sessionEnded: SessionEnded
  // The newest load: an answer to an older one, overtaken while it was out,
  // is dropped, so the page never goes back to what an earlier load saw.
  #latest = 0

  constructor(fetch: () => Promise<T>, sessionEnded: SessionEnded = endedByUnauthorized) {
    this.#fetch = fetch
    this.#sessionEnded = sessionEnded
  }

  /** Loads the data again, keeping what was shown until the answer arrives. */
  async load(): Promise<void> {
    this.failure = null
    await this.#run(true)
  }

  /**
   * Loads the data again on the page's own account (a poll, a return to the
   * page): while data is shown, a failure keeps it and goes unreported, so
   * the page never swaps itself for an error the person did not ask about.
   */
  async refresh(): Promise<void> {
    await (this.data === null ? this.load() : this.#run(false))
  }

  /** Shows `data` as the latest load, as a write that answers the page's data does. */
  set(data: T): void {
    this.#latest++
    this.data = data
    this.failure = null
  }

  async #run(reportFailure: boolean): Promise<void> {
    const load = ++this.#latest
    try {
      const data = await this.#fetch()
      if (load === this.#latest) this.data = data
    } catch (err) {
      if (!reportFailure || load !== this.#latest) return
      if ((await this.#sessionEnded(err)) || load !== this.#latest) return
      this.failure = failureOf(err)
    }
  }
}

/** Why a request failed, as a page reports it. */
export function failureOf(err: unknown): LoadFailure {
  if (!(err instanceof ApiError)) return 'failed'
  if (err.unreachable) return 'unreachable'
  return err.status === 404 ? 'not_found' : 'failed'
}
