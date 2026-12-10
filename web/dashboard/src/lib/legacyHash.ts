// The old dashboard routed on the URL's fragment (`/dashboard/#/devices`).
// Links of that form live on in installed apps and bookmarks, so each is
// mapped to the page that took its place. Its pages that are gone (the
// notification queue, the stored files and the activity feed) land on Home.

/**
 * The page path, relative to the app's root, that replaces a legacy `#/…`
 * fragment, or null when the fragment is not one.
 */
export function legacyHashTarget(hash: string): string | null {
  if (!hash.startsWith('#/')) return null

  // The old router ignored a query, so one is dropped here too.
  const route = hash.slice(2).split('?')[0]
  const [section, id] = route.split('/').filter((segment) => segment !== '')

  switch (section) {
    case 'devices':
      return '/devices'
    case 'folders':
      return id === undefined ? '/folders' : `/folders/${encodeURIComponent(decodeSegment(id))}`
    case 'login':
      return '/sign-in'
    default:
      return '/'
  }
}

// The old links encoded a folder id; a hand-typed one may not be, or may be
// malformed, in which case it is taken as it is.
function decodeSegment(segment: string): string {
  try {
    return decodeURIComponent(segment)
  } catch {
    return segment
  }
}
