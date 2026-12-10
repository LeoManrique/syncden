// A page that needs a session sends the person to sign in with the page's
// path in `?next=`, so the sign-in brings them back to it. The parameter is
// part of a URL anyone can craft, so only a path of this app is followed:
// nothing that names another host, and never the sign-in page itself.

/** The query parameter that carries the page to return to. */
export const RETURN_PARAM = 'next'

// The URL parser decides what a browser would read as another host (`//host`,
// `/\host`, a scheme) and folds `..` away; a path that stays on this made-up
// origin is a path of the app.
const PLACEHOLDER_ORIGIN = 'http://app.invalid'

const SIGN_IN_PATH = '/sign-in'

/**
 * The page to open after signing in: `next` when it is a path of this app
 * (relative to its root, with any query), otherwise Home.
 */
export function returnPath(next: string | null): string {
  if (next === null || !next.startsWith('/')) return '/'
  let url: URL
  try {
    url = new URL(next, PLACEHOLDER_ORIGIN)
  } catch {
    return '/'
  }
  if (url.origin !== PLACEHOLDER_ORIGIN) return '/'
  if (url.pathname === SIGN_IN_PATH || url.pathname.startsWith(`${SIGN_IN_PATH}/`)) return '/'
  return url.pathname + url.search + url.hash
}
