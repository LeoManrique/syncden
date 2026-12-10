import type { IconName } from '../components/icons'

/** One of a web app's places, as its frame lists it. */
export interface FramePlace {
  /** The URL path the place's link opens. */
  href: string
  title: string
  icon: IconName
  /** Whether the current page is this place or under it. */
  current: boolean
}

/**
 * Whether the page at `path` belongs to the place at `placePath`, both
 * relative to the app's root: the root only for itself, any other place for
 * its path and everything under it (a folder's page is under Folders).
 */
export function isUnder(placePath: string, path: string): boolean {
  if (placePath === '/') return path === '/'
  return path === placePath || path.startsWith(`${placePath}/`)
}
