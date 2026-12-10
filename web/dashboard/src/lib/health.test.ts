import { expect, test } from 'vitest'
import type { Device, Home } from './api.ts'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { healthOf } from './health.ts'

const NOW = Date.parse('2026-10-03T12:00:00Z')
const GB = 1024 ** 3

function device(name: string, lastSeen: string, online = false): Device {
  return { device_id: name, hostname: name, os: 'darwin', online, last_seen: lastSeen, ip_address: '', folders: [] }
}

const laptop = device('laptop', '2026-10-03T11:59:00Z', true)

// A healthy account: one online device, 1 of 10 GB used, 5 devices allowed.
function home(changes: { status?: string; used?: number; devices?: Device[]; maxDevices?: number } = {}): Home {
  return {
    plan: {
      id: 'pro',
      name: 'Pro',
      status: changes.status ?? 'active',
      storage_bytes: 10 * GB,
      max_devices: changes.maxDevices ?? 5,
      max_file_size: 0,
    },
    storage: { used_bytes: changes.used ?? GB, folders: [] },
    devices: changes.devices ?? [laptop],
    recent_changes: [],
  }
}

test('a healthy account is calm and counts its devices', () => {
  const health = healthOf(home({ devices: [laptop, device('desk', '2026-10-02T12:00:00Z')] }), NOW)
  expect(health.tone).toBe('fine')
  expect(health.title).toBe('Everything is in sync on 2 devices')
  expect(health.action).toBeNull()
})

test('a failed payment comes first and leads to the plan', () => {
  const health = healthOf(home({ status: 'past_due', used: 10 * GB }), NOW)
  expect(health.tone).toBe('error')
  expect(health.title).toBe('Your payment failed')
  expect(health.action?.path).toBe('/plan')
})

test('an unpaid subscription is a failed payment', () => {
  expect(healthOf(home({ status: 'unpaid' }), NOW).title).toBe('Your payment failed')
})

test('full storage is an error that leads to the plan', () => {
  const health = healthOf(home({ used: 10 * GB }), NOW)
  expect(health.tone).toBe('error')
  expect(health.title).toBe('Your storage is full')
  expect(health.action).toEqual({ label: 'Manage plan', path: '/plan' })
})

test('storage at the warning share is a warning with its percent', () => {
  const health = healthOf(home({ used: 9 * GB }), NOW)
  expect(health.tone).toBe('warning')
  expect(health.title).toBe('Your storage is almost full')
  expect(health.body).toContain('90%')
})

test('storage just under the warning share is calm', () => {
  expect(healthOf(home({ used: 8.9 * GB }), NOW).tone).toBe('fine')
})

test('storage outranks the device limit', () => {
  expect(healthOf(home({ used: 10 * GB, maxDevices: 1 }), NOW).title).toBe('Your storage is full')
})

test('the device limit reached leads to Devices', () => {
  const health = healthOf(home({ maxDevices: 1 }), NOW)
  expect(health.title).toBe("You've reached your device limit")
  expect(health.body).toContain('1 of 1 devices')
  expect(health.action?.path).toBe('/devices')
})

test('a device away for a week is named with its days', () => {
  const health = healthOf(home({ devices: [laptop, device('old-mac', '2026-09-24T12:00:00Z')] }), NOW)
  expect(health.tone).toBe('warning')
  expect(health.title).toBe("old-mac hasn't synced in 9 days")
  expect(health.action?.path).toBe('/devices')
})

test('a device away for six days is not yet asked about', () => {
  expect(healthOf(home({ devices: [laptop, device('desk', '2026-09-27T13:00:00Z')] }), NOW).tone).toBe('fine')
})

test('several devices away are counted', () => {
  const away = [device('a', '2026-09-01T00:00:00Z'), device('b', '2026-09-20T00:00:00Z')]
  expect(healthOf(home({ devices: [laptop, ...away] }), NOW).title).toBe("2 devices haven't synced in a week or more")
})

test('an account with no device says so quietly', () => {
  const health = healthOf(home({ devices: [] }), NOW)
  expect(health.tone).toBe('quiet')
  expect(health.title).toBe('No devices yet')
})

test('a plan with no storage is full, as the relay refuses every upload on it', () => {
  const account = home({ used: 0 })
  account.plan.storage_bytes = 0
  const health = healthOf(account, NOW)
  expect(health.tone).toBe('error')
  expect(health.title).toBe(ContractCopy.homeStorageFullTitle)
})

test('a plan with no devices has reached its limit, as the relay admits none on it', () => {
  const health = healthOf(home({ devices: [], maxDevices: 0 }), NOW)
  expect(health.title).toBe("You've reached your device limit")
  expect(health.action?.path).toBe('/devices')
})
