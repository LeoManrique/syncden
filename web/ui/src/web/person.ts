/** Someone signed in to a web app, as their Google sign-in names them. */
export interface Person {
  email: string
  /** "" when Google gave none. */
  name: string
  /** A URL, or "" when Google gave none. */
  picture: string
}
