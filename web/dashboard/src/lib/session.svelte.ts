import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
import { api, ApiError, onSessionEnded, type User } from './api.ts'

// Who is signed in, asked of the relay once per load (the session cookie is
// HttpOnly) and set by sign-in and sign-out afterwards.
//
// - unknown: nobody has asked yet.
// - checking: the question is out.
// - signedIn: `user` holds who.
// - signedOut: no session, or it ended.
// - unreachable: the relay did not answer, so whether there is a session is
//   unknown; a retry asks again.
type Phase = 'unknown' | 'checking' | 'signedIn' | 'signedOut' | 'unreachable'

class SessionStore {
  phase = $state<Phase>('unknown')
  user = $state<User | null>(null)
  // Set when the person signed out themselves, so the next sign-in starts on
  // Home rather than on the page they left.
  signedOutByUser = $state(false)
  // Set when the person deleted their account, so the sign-in page says so.
  accountDeleted = $state(false)

  // The question while it is out, so every caller waits for the same answer.
  #pending: Promise<void> | null = null

  constructor() {
    onSessionEnded(() => this.ended())
  }

  /** Asks the relay who is signed in, unless that is already known or asked. */
  check(): Promise<void> {
    if (this.#pending) return this.#pending
    if (this.phase !== 'unknown') return Promise.resolve()
    this.#pending = this.ask().finally(() => {
      this.#pending = null
    })
    return this.#pending
  }

  private async ask(): Promise<void> {
    this.phase = 'checking'
    try {
      this.signedInAs(await api.me())
    } catch (err) {
      this.user = null
      this.phase = err instanceof ApiError && err.status === 401 ? 'signedOut' : 'unreachable'
    }
  }

  /** Asks again after the relay did not answer. */
  async retry(): Promise<void> {
    this.phase = 'unknown'
    await this.check()
  }

  /** Signs in with a Google ID token, opening a new session in place of the browser's. */
  async signIn(idToken: string): Promise<void> {
    this.signedInAs(await api.signIn(idToken))
  }

  private signedInAs(user: User): void {
    this.user = user
    this.phase = 'signedIn'
    this.signedOutByUser = false
    this.accountDeleted = false
  }

  /**
   * Ends the session on the relay. A session that had already ended counts as
   * signed out; any other failure leaves the person signed in and throws.
   */
  async signOut(): Promise<void> {
    // Marked first: a refusal of an already-ended session reaches `ended()`
    // before this call returns, and the page must read it as the person's
    // own sign-out.
    this.signedOutByUser = true
    try {
      await api.signOut()
    } catch (err) {
      if (!(err instanceof ApiError && err.status === 401)) {
        this.signedOutByUser = false
        throw err
      }
    }
    this.signedOut()
  }

  /**
   * Signs the account out everywhere: every device and every web session,
   * this one included. When the relay asks for a recent sign-in, asks for it
   * in place first. Throws SignInDeclined when the person does not sign in
   * again, and any failure, leaving them signed in.
   */
  async signOutEverywhere(): Promise<void> {
    await recentSignIn.run(() => api.signOutEverywhere())
    this.signedOutByUser = true
    this.signedOut()
  }

  /**
   * Deletes the account, confirmed by its email. Asks for a recent sign-in
   * in place first when the relay wants one. Throws SignInDeclined when the
   * person does not sign in again, and any refusal, leaving them signed in.
   */
  async deleteAccount(email: string): Promise<void> {
    await recentSignIn.run(() => api.deleteAccount(email))
    this.signedOutByUser = true
    this.accountDeleted = true
    this.signedOut()
  }

  // The relay refused the session on some call: it expired or was ended
  // elsewhere. A refusal while signed out (a failed sign-in) changes nothing.
  private ended(): void {
    if (this.phase !== 'signedIn') return
    this.signedOut()
  }

  private signedOut(): void {
    this.user = null
    this.phase = 'signedOut'
  }
}

export const session = new SessionStore()
