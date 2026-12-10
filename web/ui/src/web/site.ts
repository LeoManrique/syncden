import { getContext, setContext } from 'svelte'

// The name a web app's pages carry in the browser's tab ("Devices ·
// Syncden"). The dashboard keeps the default; the operator console sets its
// own from its root layout, so its tabs are never mistaken for the
// dashboard's.

const SITE = Symbol('site')
const DEFAULT_SITE = 'Syncden'

/** Names the app for every page under the calling component. */
export function setSiteName(name: string): void {
  setContext(SITE, name)
}

/** The app's name; call it while a component initialises. */
export function siteName(): string {
  return getContext<string | undefined>(SITE) ?? DEFAULT_SITE
}
