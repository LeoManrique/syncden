import { ContractCopy } from '../contract/copy'
import { osName } from '../utils/devices'
import { fillCopy, formatTimeAgo } from '../utils/format'
import type { Device } from './types.ts'

// How the web apps name a device and say when it was last seen. The relay
// sends "" for a name or a system the device never reported.

/** A device's system in words, or null when it never reported one. */
export function systemOf(os: string): string | null {
  return os === '' ? null : osName(os)
}

/** A device's name, or its system's when it reported none. */
export function deviceName(name: string, os: string): string {
  if (name !== '') return name
  const system = systemOf(os)
  return system === null ? 'Unnamed device' : `${system} device`
}

/** When the device was last seen, in words. */
export function lastSeenOf(device: Device, now: number): string {
  return fillCopy(ContractCopy.devicesLastSeen, { time: formatTimeAgo(device.last_seen, now).label })
}

/** How long a device may stay away before Home asks about it. */
const AWAY_AFTER_DAYS = 7

const DAY_MS = 24 * 60 * 60 * 1000

/** Whole days since the device was last seen. */
export function daysAway(device: Device, now: number): number {
  const seen = Date.parse(device.last_seen)
  return Number.isNaN(seen) ? 0 : Math.floor((now - seen) / DAY_MS)
}

/** The devices not seen for `AWAY_AFTER_DAYS` or more, the longest away first. */
export function awayDevices(devices: Device[], now: number): Device[] {
  return devices
    .filter((d) => !d.online && daysAway(d, now) >= AWAY_AFTER_DAYS)
    .sort((a, b) => daysAway(b, now) - daysAway(a, now))
}
