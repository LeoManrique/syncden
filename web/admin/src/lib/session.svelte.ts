import { ApiError } from '@syncden/ui/web/http.ts'
import { api, onMaybeSignedOut, type Operator } from './api.ts'

// Who is signed in to the console. A session is there on load; when it ends,
// the API answers 404 and the console leaves for static/sign-in.html.
//
// - checking: the question is out.
// - signedIn: `operator` holds who.
// - unreachable: the relay did not answer; a retry asks again.
// - signedOut: the session ended, and the console is leaving for the
//   sign-in page.
type Phase = 'checking' | 'signedIn' | 'unreachable' | 'signedOut'

/** The sign-in page, set to come back to `path` (from the host's root, with its query). */
export function signInHref(path: string): string {
  return `/sign-in.html?next=${encodeURIComponent(path)}`
}

class SessionStore {
  phase = $state<Phase>('checking')
  operator = $state<Operator | null>(null)

  #pending: Promise<void> | null = null

  constructor() {
    onMaybeSignedOut(() => void this.check())
  }

  /** Asks the relay who is signed in, unless the question is already out. */
  check(): Promise<void> {
    this.#pending ??= this.#ask().finally(() => {
      this.#pending = null
    })
    return this.#pending
  }

  async #ask(): Promise<void> {
    if (this.phase !== 'signedIn') this.phase = 'checking'
    try {
      this.operator = await api.me()
      this.phase = 'signedIn'
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) {
        this.#leave()
        return
      }
      // A failed question while signed in leaves the console as it is: the
      // page that asked shows its own failure.
      if (this.phase !== 'signedIn') this.phase = 'unreachable'
    }
  }

  /** Ends the session on the relay and leaves for the sign-in page. */
  async signOut(): Promise<void> {
    await api.signOut()
    location.assign('/sign-in.html')
  }

  // The session ended: the sign-in page, set to return here.
  #leave(): void {
    this.phase = 'signedOut'
    location.assign(signInHref(location.pathname + location.search))
  }
}

export const session = new SessionStore()

/**
 * Whether err is the session ending: a 404 from the console's API after
 * which the session store, asking who is signed in, finds no one and leaves
 * for the sign-in page. A 404 while the session is still open is a record
 * that does not exist, which the page shows.
 */
export async function sessionEnded(err: unknown): Promise<boolean> {
  if (!(err instanceof ApiError) || err.status !== 404) return false
  await session.check()
  return session.phase !== 'signedIn'
}
