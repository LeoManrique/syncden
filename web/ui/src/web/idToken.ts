// What a page may read from a Google ID token before the relay checks it.
// The page trusts nothing in it: the relay verifies the token, and this only
// tells the page who the person chose in Google's account chooser.

/**
 * The Google account id (`sub`) an ID token names, or null when the token
 * is not one the page can read. The signature is not checked.
 */
export function subjectOf(idToken: string): string | null {
  const payload = idToken.split('.')[1]
  if (!payload) return null
  try {
    const base64 = payload.replace(/-/g, '+').replace(/_/g, '/')
    const claims: unknown = JSON.parse(atob(base64.padEnd(base64.length + ((4 - (base64.length % 4)) % 4), '=')))
    if (typeof claims !== 'object' || claims === null) return null
    const sub = (claims as { sub?: unknown }).sub
    return typeof sub === 'string' && sub !== '' ? sub : null
  } catch {
    return null
  }
}
