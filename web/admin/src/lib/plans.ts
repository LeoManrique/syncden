import { formatSize, pluralize } from '@syncden/ui/utils/format'
import { formatPrice } from '@syncden/ui/web/money.ts'
import type { ConsolePrice, PlanCatalog, PlanFields, PlanImpact } from './api.ts'
import { formatDay } from './dates.ts'

// How the Plans pages read and write a plan. The relay keeps limits in
// bytes, counts and days; the operator enters them in units (MB, GB, TB, in
// base 1024 as the apps show sizes), and a summary line reads them back.

export type SizeUnit = 'MB' | 'GB' | 'TB'

const UNIT_BYTES: Record<SizeUnit, number> = { MB: 1024 ** 2, GB: 1024 ** 3, TB: 1024 ** 4 }

export const sizeUnits: SizeUnit[] = ['MB', 'GB', 'TB']

/** A size as the operator enters it: an amount in a unit. */
export interface SizeInput {
  amount: string
  unit: SizeUnit
}

/**
 * `bytes` in the largest unit it fills at least once: 100 GB, 1.5 TB, 512 MB.
 * Each unit is a power of two, so the amount converts back to the same bytes.
 */
export function sizeInputOf(bytes: number): SizeInput {
  const unit = [...sizeUnits].reverse().find((u) => bytes >= UNIT_BYTES[u]) ?? 'MB'
  return { amount: String(bytes / UNIT_BYTES[unit]), unit }
}

/** The bytes an entered size stands for, or null when the amount is not a number. */
export function bytesOf(size: SizeInput): number | null {
  const amount = decimalOf(size.amount)
  return amount === null ? null : Math.round(amount * UNIT_BYTES[size.unit])
}

// A plain decimal number ("100", "1.5"), or null.
function decimalOf(text: string): number | null {
  const trimmed = text.trim()
  return /^\d+(\.\d+)?$/.test(trimmed) ? Number(trimmed) : null
}

// A whole number ("20"), or null.
function wholeOf(text: string): number | null {
  const trimmed = text.trim()
  return /^\d+$/.test(trimmed) ? Number(trimmed) : null
}

/** A plan as its form holds it, every number as typed. */
export interface PlanDraft {
  name: string
  description: string
  storage: SizeInput
  maxDevices: string
  /** Whether files have a largest size; without one, `fileSize` is ignored. */
  fileSizeLimited: boolean
  fileSize: SizeInput
  maxVersions: string
  trialDays: string
  listed: boolean
}

/** What an operator sets of `plan`, without what the relay adds to it. */
export function planFieldsOf(plan: PlanFields): PlanFields {
  const { name, description, storage_bytes, max_devices, max_file_size, max_versions, trial_days, listed } = plan
  return { name, description, storage_bytes, max_devices, max_file_size, max_versions, trial_days, listed }
}

/** The form's start for `fields`. */
export function draftOf(fields: PlanFields): PlanDraft {
  return {
    name: fields.name,
    description: fields.description,
    storage: sizeInputOf(fields.storage_bytes),
    maxDevices: String(fields.max_devices),
    fileSizeLimited: fields.max_file_size > 0,
    fileSize: sizeInputOf(fields.max_file_size > 0 ? fields.max_file_size : 1024 ** 3),
    maxVersions: String(fields.max_versions),
    trialDays: String(fields.trial_days),
    listed: fields.listed,
  }
}

/** A draft read as a plan's fields, and what was typed that is not a number, by the relay's field names. */
export interface ReadDraft {
  fields: PlanFields
  errors: Record<string, string>
}

/**
 * Reads a draft into the fields the relay takes. A number that does not
 * parse is an error under its field and reads as 0 in `fields`; every other
 * rule is the relay's, whose errors come back under the same names.
 */
export function readDraft(draft: PlanDraft): ReadDraft {
  const errors: Record<string, string> = {}
  const read = (field: string, value: number | null, message: string): number => {
    if (value === null) errors[field] = message
    return value ?? 0
  }
  const fields: PlanFields = {
    name: draft.name.trim(),
    description: draft.description.trim(),
    storage_bytes: read('storage_bytes', bytesOf(draft.storage), 'Enter the storage as a number.'),
    max_devices: read('max_devices', wholeOf(draft.maxDevices), 'Enter the devices as a whole number.'),
    max_file_size: draft.fileSizeLimited ? read('max_file_size', bytesOf(draft.fileSize), 'Enter the largest file as a number.') : 0,
    max_versions: read('max_versions', wholeOf(draft.maxVersions), 'Enter the versions as a whole number.'),
    trial_days: read('trial_days', wholeOf(draft.trialDays), 'Enter the trial as a whole number of days.'),
    listed: draft.listed,
  }
  return { fields, errors }
}

/** The plan's limits in one line: "100 GB, 20 devices, 5 GB per file, 30 versions, 14-day trial". */
export function planSummary(fields: PlanFields): string {
  const parts = [
    formatSize(fields.storage_bytes),
    pluralize(fields.max_devices, 'device'),
    fields.max_file_size > 0 ? `${formatSize(fields.max_file_size)} per file` : 'any file size',
    pluralize(fields.max_versions, 'version'),
  ]
  if (fields.trial_days > 0) parts.push(`${fields.trial_days}-day trial`)
  return parts.join(', ')
}

/** The storage in force: the plan's, unless the relay's cap is lower. A cap of 0 is none. */
export function enforcedStorage(storageBytes: number, catalog: PlanCatalog): number {
  return catalog.storage_cap > 0 && storageBytes > catalog.storage_cap ? catalog.storage_cap : storageBytes
}

/** The largest file in force: the plan's, unless the relay's cap is lower. 0 is no limit, on either side. */
export function enforcedFileSize(maxFileSize: number, catalog: PlanCatalog): number {
  if (catalog.file_size_cap <= 0) return maxFileSize
  return maxFileSize <= 0 || maxFileSize > catalog.file_size_cap ? catalog.file_size_cap : maxFileSize
}

/** One field a save changes, as the save bar lists it. */
export interface FieldChange {
  key: keyof PlanFields
  label: string
  from: string
  to: string
}

const fileSize = (bytes: number) => (bytes > 0 ? formatSize(bytes) : 'No limit')
const days = (n: number) => (n > 0 ? pluralize(n, 'day') : 'None')

// Each field the save bar names, with how it reads.
const FIELD_READS: { key: keyof PlanFields; label: string; read: (fields: PlanFields) => string }[] = [
  { key: 'name', label: 'Name', read: (f) => f.name },
  { key: 'description', label: 'Description', read: (f) => f.description || 'None' },
  { key: 'storage_bytes', label: 'Storage', read: (f) => formatSize(f.storage_bytes) },
  { key: 'max_devices', label: 'Devices', read: (f) => String(f.max_devices) },
  { key: 'max_file_size', label: 'Largest file', read: (f) => fileSize(f.max_file_size) },
  { key: 'max_versions', label: 'Versions', read: (f) => String(f.max_versions) },
  { key: 'trial_days', label: 'Trial', read: (f) => days(f.trial_days) },
  { key: 'listed', label: 'For sale', read: (f) => (f.listed ? 'Yes' : 'No') },
]

/** What changes from `before` to `after`, field by field, in the form's order. */
export function planChanges(before: PlanFields, after: PlanFields): FieldChange[] {
  return FIELD_READS.filter(({ key }) => before[key] !== after[key]).map(({ key, label, read }) => ({
    key,
    label,
    from: read(before),
    to: read(after),
  }))
}

// A per-file limit as a number to compare: no limit is the largest.
const fileLimit = (bytes: number) => (bytes > 0 ? bytes : Infinity)

/**
 * Which limits in force `after` lowers from `before`: storage and file size
 * as the relay's caps leave them, since a change above a cap changes nothing
 * an account meets.
 */
export function loweredLimits(before: PlanFields, after: PlanFields, caps: PlanCatalog) {
  const fileSize = (fields: PlanFields) => fileLimit(enforcedFileSize(fields.max_file_size, caps))
  return {
    storage: enforcedStorage(after.storage_bytes, caps) < enforcedStorage(before.storage_bytes, caps),
    devices: after.max_devices < before.max_devices,
    fileSize: fileSize(after) < fileSize(before),
    versions: after.max_versions < before.max_versions,
  }
}

/** Whether `after` lowers any limit in force, which asks for the impact before saving. */
export function lowersAnyLimit(before: PlanFields, after: PlanFields, caps: PlanCatalog): boolean {
  return Object.values(loweredLimits(before, after, caps)).some(Boolean)
}

/**
 * What lower limits do to the accounts on the plan, a sentence per lowered
 * limit that puts any account over it.
 */
export function impactLines(impact: PlanImpact, before: PlanFields, after: PlanFields, caps: PlanCatalog): string[] {
  const lowered = loweredLimits(before, after, caps)
  const lines = [`${pluralize(impact.users, 'account')} ${impact.users === 1 ? 'is' : 'are'} on this plan.`]
  // The verb agrees with the count: "1 account has", "2 accounts have".
  const over = (count: number, one: string, many: string) => `${pluralize(count, 'account')} ${count === 1 ? one : many}.`
  if (lowered.storage && impact.over_storage > 0) {
    lines.push(over(impact.over_storage, 'stores more than the new storage', 'store more than the new storage'))
  }
  if (lowered.devices && impact.over_devices > 0) {
    lines.push(over(impact.over_devices, 'has more devices than the new limit', 'have more devices than the new limit'))
  }
  if (lowered.fileSize && impact.over_file_size > 0) {
    lines.push(over(impact.over_file_size, 'has a file larger than the new limit', 'have a file larger than the new limit'))
  }
  if (lowered.versions && impact.over_versions > 0) {
    lines.push(over(impact.over_versions, 'keeps more versions of a file than the new limit', 'keep more versions of a file than the new limit'))
  }
  if (lines.length === 1) lines.push('None of them is over the new limits.')
  return lines
}

/**
 * A plan id made from its name: lower-case letters and digits, words joined
 * by single hyphens, at most 32 characters, as the relay takes one.
 */
export function slugOf(name: string): string {
  return name
    .normalize('NFKD')
    .replace(/[̀-ͯ]/g, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 32)
    .replace(/-+$/, '')
}

/** One currency's prices, oldest first. */
export interface PriceTimeline {
  currency: string
  entries: ConsolePrice[]
}

/** The plan's prices by currency: the relay's currencies in its order, then any other a plan holds. */
export function priceTimelines(prices: ConsolePrice[], currencies: string[]): PriceTimeline[] {
  const held = [...new Set(prices.map((p) => p.currency))]
  const order = [...currencies, ...held.filter((c) => !currencies.includes(c)).sort()]
  return order
    .map((currency) => ({
      currency,
      entries: prices.filter((p) => p.currency === currency).sort((a, b) => a.starts_at.localeCompare(b.starts_at)),
    }))
    .filter((t) => t.entries.length > 0)
}

/**
 * The prices in one line, per currency the one in force and the next ahead:
 * "€3 · €4 from 1 Nov 2026 · $3". "" when the plan has none.
 */
export function priceLine(prices: ConsolePrice[], currencies: string[], locale: string): string {
  return priceTimelines(prices, currencies)
    .flatMap(({ entries }) => {
      const current = entries.find((p) => p.phase === 'current')
      const next = entries.find((p) => p.phase === 'future')
      const parts = current ? [formatPrice(current)] : []
      if (next) parts.push(`${formatPrice(next)} from ${formatDay(next.starts_at, locale)}`)
      return parts
    })
    .join(' · ')
}

/** An amount of money as typed ("3", "2.99") in cents, or null when it is not one. */
export function centsOf(amount: string): number | null {
  const trimmed = amount.trim()
  if (!/^\d+(\.\d{1,2})?$/.test(trimmed)) return null
  return Math.round(Number(trimmed) * 100)
}

/** Cents as the amount field shows them: "3", "2.99". */
export function amountOf(cents: number): string {
  return cents % 100 === 0 ? String(cents / 100) : (cents / 100).toFixed(2)
}
