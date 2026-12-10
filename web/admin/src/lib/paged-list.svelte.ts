import { failureOf, type LoadFailure } from '@syncden/ui/web/loader.svelte.ts'
import { sessionEnded } from './session.svelte.ts'

// A list read a page at a time for one query: the first page, then each page
// "Load more" adds under it. A new query starts over, and an answer to an
// older query is dropped. The audit log, the webhook events and a user's
// diagnostics read this way, each paging by the cursor its route gives.

/** A page of a list: its items, and the cursor of the next page, null after the last. */
export interface ListPage<T, C> {
  items: T[]
  next: C | null
}

/** Asks the relay for the page of `query` from cursor `after`, or the first page when it is undefined. */
export type FetchPage<Q, T, C> = (query: Q, after: C | undefined) => Promise<ListPage<T, C>>

export class PagedList<Q, T, C = number> {
  items = $state<T[] | null>(null)
  /** Why the first page did not load. */
  failure = $state<LoadFailure | null>(null)
  /** Whether a page past the ones shown exists. */
  hasMore = $state(false)
  loadingMore = $state(false)
  moreFailed = $state(false)

  readonly #fetch: FetchPage<Q, T, C>
  #query: Q | undefined
  #next: C | null = null
  #generation = 0

  constructor(fetch: FetchPage<Q, T, C>) {
    this.#fetch = fetch
  }

  /** Loads the first page for query, in place of anything shown. */
  async load(query: Q): Promise<void> {
    const generation = ++this.#generation
    this.#query = query
    this.items = null
    this.failure = null
    this.loadingMore = false
    this.moreFailed = false
    try {
      const page = await this.#fetch(query, undefined)
      if (generation !== this.#generation) return
      this.items = page.items
      this.#take(page.next)
    } catch (err) {
      if (generation !== this.#generation || (await sessionEnded(err)) || generation !== this.#generation) return
      this.failure = failureOf(err)
    }
  }

  /** Adds the next page under the items shown. */
  async more(): Promise<void> {
    if (!this.hasMore || this.loadingMore || this.#query === undefined || this.#next === null) return
    const generation = this.#generation
    this.loadingMore = true
    this.moreFailed = false
    try {
      const page = await this.#fetch(this.#query, this.#next)
      if (generation !== this.#generation) return
      this.items = [...(this.items ?? []), ...page.items]
      this.#take(page.next)
    } catch (err) {
      if (generation !== this.#generation || (await sessionEnded(err)) || generation !== this.#generation) return
      this.moreFailed = true
    } finally {
      if (generation === this.#generation) this.loadingMore = false
    }
  }

  #take(next: C | null) {
    this.#next = next
    this.hasMore = next !== null
  }
}
