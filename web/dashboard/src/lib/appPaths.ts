import { resolve } from '$app/paths'

// The app is served under a base path (`/dashboard`). Links to its pages are
// built with `resolve()`; these two cover the paths that are only known at
// run time, such as the page to return to after signing in.

// The app's root without its trailing slash.
const root = resolve('/').replace(/\/$/, '')

/** The URL path of a page path relative to the app's root (`/devices`). */
export function appHref(path: string): string {
  return root + path
}

/** A URL path's page path relative to the app's root; the root is `/`. */
export function appPath(pathname: string): string {
  const path = pathname.startsWith(root) ? pathname.slice(root.length) : pathname
  return path === '' ? '/' : path
}
