import { ApiError } from './http.ts'

// A destructive change the relay refuses with `reauth_required` asks the
// person to sign in again in place, then sends the change once more. The
// app's frame shows SignInAgainDialog while `asking` is set.

/** The person closed the sign-in without signing in, so the change was not sent again. */
export class SignInDeclined extends Error {
  constructor() {
    super('the person did not sign in again')
    this.name = 'SignInDeclined'
  }
}

class RecentSignIn {
  /** Whether the page is asking the person to sign in again. */
  asking = $state(false)

  // Every change waiting on the answer: two can be refused at once.
  #waiting: ((signedIn: boolean) => void)[] = []

  /**
   * Runs `change`; when the relay asks for a recent sign-in, asks the
   * person to sign in again and runs it once more. Throws SignInDeclined
   * when they do not.
   */
  async run<T>(change: () => Promise<T>): Promise<T> {
    try {
      return await change()
    } catch (err) {
      if (!(err instanceof ApiError) || err.code !== 'reauth_required') throw err
    }
    if (!(await this.#ask())) throw new SignInDeclined()
    return change()
  }

  /** The dialog's answer: the person signed in again, or closed it. */
  answer(signedIn: boolean): void {
    this.asking = false
    const waiting = this.#waiting
    this.#waiting = []
    for (const resume of waiting) resume(signedIn)
  }

  #ask(): Promise<boolean> {
    this.asking = true
    return new Promise((resume) => this.#waiting.push(resume))
  }
}

export const recentSignIn = new RecentSignIn()
