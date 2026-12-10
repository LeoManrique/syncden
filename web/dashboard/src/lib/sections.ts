import type { IconName } from '@syncden/ui/components/icons'

/** One of the dashboard's sections, as the frame lists it. */
export interface Section {
  /** The section's path, relative to the app's root. */
  path: '/' | '/devices' | '/folders' | '/plan' | '/account'
  title: string
  icon: IconName
}

/** The sections the frame lists as places, in order. */
export const places: Section[] = [
  { path: '/', title: 'Home', icon: 'home' },
  { path: '/devices', title: 'Devices', icon: 'device' },
  { path: '/folders', title: 'Folders', icon: 'folder' },
  { path: '/plan', title: 'Plan & billing', icon: 'card' },
]

/** Account, which the frame shows as the signed-in person at its foot. */
export const accountSection: Section = { path: '/account', title: 'Account', icon: 'account' }
