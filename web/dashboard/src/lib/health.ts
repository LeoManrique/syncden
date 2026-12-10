import type { IconName } from '@syncden/ui/components/icons'
import type { StatusTone } from '@syncden/ui/components/tone'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { ContractPolicy } from '@syncden/ui/contract/policy'
import { fillCopy, formatSize, planTitle, pluralize } from '@syncden/ui/utils/format'
import type { Home } from './api.ts'
import { awayDevices, daysAway, deviceName } from '@syncden/ui/account/devices.ts'

// Home's headline: the worst thing about the account and what fixes it, or
// a calm line when nothing needs the person. Judged only from what the relay
// knows: it sees each device's last contact, not whether it has caught up.
// The plan's storage and device limits are read as the relay enforces them:
// a limit of 0 allows nothing, so it is full or reached from the start.

/** Where a headline's action goes, relative to the app's root. */
type HealthActionPath = '/plan' | '/devices'

export interface Health {
  tone: StatusTone
  icon: IconName
  title: string
  body: string
  action: { label: string; path: HealthActionPath } | null
}

// Stripe's statuses of a subscription whose payment failed: `past_due` while
// it retries, `unpaid` once it stopped retrying.
const PAYMENT_FAILED = new Set(['past_due', 'unpaid'])

/** The share of the plan's storage in use, in whole percent; a plan with no storage is full. */
export function storagePercent(home: Home): number {
  const quota = home.plan.storage_bytes
  return quota > 0 ? Math.floor((home.storage.used_bytes / quota) * 100) : 100
}

/** Home's headline for the account, judged at `now`. */
export function healthOf(home: Home, now: number): Health {
  const plan = planTitle(home.plan.name, home.plan.id)
  const quota = home.plan.storage_bytes
  const percent = storagePercent(home)

  if (PAYMENT_FAILED.has(home.plan.status)) {
    return {
      tone: 'error',
      icon: 'card',
      title: 'Your payment failed',
      body: `Update your payment method to keep the ${plan} plan.`,
      action: { label: 'Update payment method', path: '/plan' },
    }
  }
  if (home.storage.used_bytes >= quota) {
    return {
      tone: 'error',
      icon: 'cloud',
      title: ContractCopy.homeStorageFullTitle,
      body: `You've used all ${formatSize(quota)} of the ${plan} plan. New changes stop syncing until there is room: delete what you no longer need, or upgrade your plan.`,
      action: { label: ContractCopy.homeManagePlan, path: '/plan' },
    }
  }
  if (percent >= ContractPolicy.storageWarningPercent) {
    return {
      tone: 'warning',
      icon: 'cloud',
      title: ContractCopy.homeStorageTitle,
      body: fillCopy(ContractCopy.homeStorageBody, { percent, quota: formatSize(quota), plan }),
      action: { label: ContractCopy.homeManagePlan, path: '/plan' },
    }
  }
  const max = home.plan.max_devices
  if (home.devices.length >= max) {
    return {
      tone: 'warning',
      icon: 'device',
      title: "You've reached your device limit",
      body: `${home.devices.length} of ${max} devices on the ${plan} plan. ${ContractCopy.homeDeviceLimitBody}`,
      action: { label: ContractCopy.homeManageDevices, path: '/devices' },
    }
  }
  const away = awayDevices(home.devices, now)
  if (away.length > 0) {
    const first = away[0]
    return {
      tone: 'warning',
      icon: 'device',
      title:
        away.length === 1
          ? `${deviceName(first.hostname, first.os)} hasn't synced in ${pluralize(daysAway(first, now), 'day')}`
          : `${away.length} devices haven't synced in a week or more`,
      body: 'Open Syncden on it to catch up. If you no longer use it, remove it to free its place.',
      action: { label: ContractCopy.homeManageDevices, path: '/devices' },
    }
  }
  if (home.devices.length === 0) {
    return {
      tone: 'quiet',
      icon: 'device',
      title: 'No devices yet',
      body: 'Sign in to Syncden on a computer or phone to start syncing your folders.',
      action: null,
    }
  }
  return {
    tone: 'fine',
    icon: 'check',
    title: `Everything is in sync on ${pluralize(home.devices.length, 'device')}`,
    body: `You're on the ${plan} plan.`,
    action: null,
  }
}
