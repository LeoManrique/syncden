import { appHref } from '#lib/appPaths.ts'
import { legacyHashTarget } from '#lib/legacyHash.ts'

// Runs once, before the router reads the URL: an old dashboard link
// (`/dashboard/#/devices`) becomes the page that replaced it, in place, so
// Back does not return to the old form.
export function init(): void {
  const target = legacyHashTarget(location.hash)
  if (target !== null) history.replaceState(history.state, '', appHref(target))
}
