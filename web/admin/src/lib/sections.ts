import type { IconName } from '@syncden/ui/components/icons'

/** One of the console's sections, as the frame lists it. */
export interface Section {
  /** The section's path, from the host's root. */
  path: '/' | '/users' | '/plans' | '/billing' | '/audit'
  title: string
  icon: IconName
}

/** The sections, in the frame's order. */
export const sections: Section[] = [
  { path: '/', title: 'Overview', icon: 'home' },
  { path: '/users', title: 'Users', icon: 'account' },
  { path: '/plans', title: 'Plans', icon: 'sparkle' },
  { path: '/billing', title: 'Billing', icon: 'card' },
  { path: '/audit', title: 'Audit log', icon: 'history' },
]
