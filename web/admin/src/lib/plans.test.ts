import { expect, test } from 'vitest'
import type { ConsolePrice, PlanCatalog, PlanFields } from './api.ts'
import {
  amountOf,
  bytesOf,
  centsOf,
  draftOf,
  enforcedFileSize,
  enforcedStorage,
  impactLines,
  lowersAnyLimit,
  planChanges,
  planSummary,
  priceLine,
  priceTimelines,
  readDraft,
  sizeInputOf,
  slugOf,
} from './plans.ts'

const GB = 1024 ** 3

const pro: PlanFields = {
  name: 'Pro',
  description: 'For one person',
  storage_bytes: 100 * GB,
  max_devices: 20,
  max_file_size: 5 * GB,
  max_versions: 30,
  trial_days: 14,
  listed: true,
}

const noCaps: PlanCatalog = { currencies: ['eur', 'usd'], billing: true, storage_cap: 0, file_size_cap: 0 }

function price(fields: Partial<ConsolePrice>): ConsolePrice {
  return {
    id: 1,
    currency: 'eur',
    amount_cents: 300,
    starts_at: '2026-10-01T00:00:00Z',
    phase: 'current',
    stripe: 'created',
    subscribers: 0,
    ...fields,
  }
}

test('a size reads in the largest unit it fills', () => {
  expect(sizeInputOf(100 * GB)).toEqual({ amount: '100', unit: 'GB' })
  expect(sizeInputOf(512 * 1024 ** 2)).toEqual({ amount: '512', unit: 'MB' })
  expect(sizeInputOf(1.5 * 1024 * GB)).toEqual({ amount: '1.5', unit: 'TB' })
})

test('a size converts back to the same bytes', () => {
  const bytes = 7 * GB + 3 * 1024 ** 2
  expect(bytesOf(sizeInputOf(bytes))).toBe(bytes)
})

test('a size that is not a number reads as none', () => {
  expect(bytesOf({ amount: 'ten', unit: 'GB' })).toBeNull()
})

test('a plan’s form reads back as the same fields', () => {
  expect(readDraft(draftOf(pro))).toEqual({ fields: pro, errors: {} })
})

test('a plan without a largest file reads as no limit', () => {
  const draft = { ...draftOf(pro), fileSizeLimited: false }
  expect(readDraft(draft).fields.max_file_size).toBe(0)
})

test('a number that does not parse is an error under its field', () => {
  const draft = { ...draftOf(pro), maxDevices: '2.5' }
  expect(readDraft(draft).errors).toEqual({ max_devices: 'Enter the devices as a whole number.' })
})

test('the summary names every limit', () => {
  expect(planSummary(pro)).toBe('100 GB, 20 devices, 5 GB per file, 30 versions, 14-day trial')
})

test('the summary of a plan with no file limit and no trial says so', () => {
  expect(planSummary({ ...pro, max_file_size: 0, trial_days: 0 })).toBe('100 GB, 20 devices, any file size, 30 versions')
})

test('a cap below the plan’s storage is the storage in force', () => {
  expect(enforcedStorage(100 * GB, { ...noCaps, storage_cap: 50 * GB })).toBe(50 * GB)
  expect(enforcedStorage(100 * GB, noCaps)).toBe(100 * GB)
})

test('a file size cap holds a plan with no file limit to it', () => {
  expect(enforcedFileSize(0, { ...noCaps, file_size_cap: 2 * GB })).toBe(2 * GB)
  expect(enforcedFileSize(GB, { ...noCaps, file_size_cap: 2 * GB })).toBe(GB)
})

test('the changes name each changed field with how it reads', () => {
  expect(planChanges(pro, { ...pro, storage_bytes: 50 * GB, listed: false })).toEqual([
    { key: 'storage_bytes', label: 'Storage', from: '100 GB', to: '50 GB' },
    { key: 'listed', label: 'For sale', from: 'Yes', to: 'No' },
  ])
})

test('removing the file limit raises it', () => {
  expect(lowersAnyLimit(pro, { ...pro, max_file_size: 0 }, noCaps)).toBe(false)
})

test('setting a file limit where there was none lowers it', () => {
  expect(lowersAnyLimit({ ...pro, max_file_size: 0 }, pro, noCaps)).toBe(true)
})

test('a lower limit still above the relay\'s cap lowers nothing in force', () => {
  const capped: PlanCatalog = { ...noCaps, storage_cap: 50 * GB, file_size_cap: 2 * GB }
  expect(lowersAnyLimit(pro, { ...pro, storage_bytes: 80 * GB, max_file_size: 3 * GB }, capped)).toBe(false)
})

test('a lower limit under the relay\'s cap lowers it', () => {
  const capped: PlanCatalog = { ...noCaps, file_size_cap: 2 * GB }
  expect(lowersAnyLimit(pro, { ...pro, max_file_size: GB }, capped)).toBe(true)
})

test('the impact names only the lowered limits accounts are over', () => {
  const impact = { users: 3, over_storage: 1, over_devices: 2, over_file_size: 0, over_versions: 0 }
  expect(impactLines(impact, pro, { ...pro, storage_bytes: 10 * GB }, noCaps)).toEqual([
    '3 accounts are on this plan.',
    '1 account stores more than the new storage.',
  ])
  expect(impactLines(impact, pro, { ...pro, max_devices: 1 }, noCaps)).toEqual([
    '3 accounts are on this plan.',
    '2 accounts have more devices than the new limit.',
  ])
})

test('an impact with nobody over says so', () => {
  const impact = { users: 1, over_storage: 0, over_devices: 0, over_file_size: 0, over_versions: 0 }
  expect(impactLines(impact, pro, { ...pro, max_devices: 5 }, noCaps)).toEqual(['1 account is on this plan.', 'None of them is over the new limits.'])
})

test('an id is made from the name', () => {
  expect(slugOf('Pro Família 2026!')).toBe('pro-familia-2026')
})

test('an id is cut to 32 characters without a trailing hyphen', () => {
  expect(slugOf('a'.repeat(31) + ' b')).toBe('a'.repeat(31))
})

test('the timelines follow the relay’s currencies, each oldest first', () => {
  const prices = [
    price({ id: 1, currency: 'usd' }),
    price({ id: 2, starts_at: '2026-11-01T00:00:00Z', phase: 'future' }),
    price({ id: 3 }),
  ]
  expect(priceTimelines(prices, ['eur', 'usd']).map((t) => [t.currency, t.entries.map((p) => p.id)])).toEqual([
    ['eur', [3, 2]],
    ['usd', [1]],
  ])
})

test('the price line gives the price in force and the next', () => {
  const prices = [
    price({ phase: 'past', amount_cents: 200, starts_at: '2026-09-01T00:00:00Z' }),
    price({}),
    price({ amount_cents: 400, starts_at: '2026-11-01T12:00:00Z', phase: 'future' }),
  ]
  expect(priceLine(prices, ['eur'], 'en-US')).toBe('€3 · €4 from Nov 1, 2026')
})

test('money reads as cents', () => {
  expect(centsOf('2.99')).toBe(299)
  expect(centsOf('3')).toBe(300)
  expect(centsOf('3.999')).toBeNull()
  expect(amountOf(299)).toBe('2.99')
  expect(amountOf(300)).toBe('3')
})
