import { formatSize, pluralize } from '../utils/format.ts'
import { regionOf } from './locale.ts'
import type { PlanPrice } from './money.ts'

// The plans on offer as GET /api/v1/billing/plans lists them, shared by every
// page that shows prices. Prices are monthly; the relay sells each plan in
// the currencies it has a price for.

/** A plan on offer. */
export interface PlanOffer {
  id: string
  name: string
  description: string
  storage_bytes: number
  max_devices: number
  /** 0 is no limit. */
  max_file_size: number
  max_versions: number
  trial_days: number
  sort_order: number
  /** None or empty for Free, which has no price. */
  prices: PlanPrice[] | null
}

/**
 * The regions whose people are shown euros first: the EU, the EEA and
 * Switzerland, where euro prices are the familiar ones, and the countries
 * outside them that pay in euros.
 */
const EUR_REGIONS = new Set([
  'AT', 'BE', 'BG', 'HR', 'CY', 'CZ', 'DK', 'EE', 'FI', 'FR', 'DE', 'GR', 'HU', 'IE', 'IT', 'LV',
  'LT', 'LU', 'MT', 'NL', 'PL', 'PT', 'RO', 'SK', 'SI', 'ES', 'SE', 'IS', 'LI', 'NO', 'CH',
  'AD', 'MC', 'SM', 'VA', 'ME', 'XK',
])

/** The currencies any plan is priced in, in code order. */
export function pricedCurrencies(plans: PlanOffer[]): string[] {
  return [...new Set(plans.flatMap((p) => (p.prices ?? []).map((price) => price.currency)))].sort()
}

/** The currency a reader in `locale`'s region pays in: euros in Europe, dollars elsewhere. */
export function localCurrency(locale: string): string {
  return EUR_REGIONS.has(regionOf(locale)) ? 'eur' : 'usd'
}

/**
 * The currency to show prices in: the one picked before if it is still
 * priced, else the local one if priced, else the first priced; null when
 * nothing is priced.
 */
export function pickCurrency(picked: string | null, local: string, priced: string[]): string | null {
  if (picked !== null && priced.includes(picked)) return picked
  if (priced.includes(local)) return local
  return priced[0] ?? null
}

/** Whether `plan` costs nothing: it has no price anywhere. */
export function isFree(plan: PlanOffer): boolean {
  return plan.prices === null || plan.prices.length === 0
}

/** `plan`'s price in `currency`, or null when it has none there. */
export function priceIn(plan: PlanOffer, currency: string): PlanPrice | null {
  return plan.prices?.find((p) => p.currency === currency) ?? null
}

/**
 * The plans a reader paying in `currency` can buy: the free ones and those
 * priced in it, and the plan `keep` names whatever its prices (an account's
 * own), in the relay's order.
 */
export function plansIn(plans: PlanOffer[], currency: string, keep?: string): PlanOffer[] {
  return plans
    .filter((p) => isFree(p) || p.id === keep || priceIn(p, currency) !== null)
    .sort((a, b) => a.sort_order - b.sort_order)
}

/** What `plan` gives, one line each. */
export function planFeatures(plan: PlanOffer): string[] {
  return [
    `${formatSize(plan.storage_bytes)} of storage`,
    pluralize(plan.max_devices, 'device'),
    plan.max_file_size > 0 ? `Files up to ${formatSize(plan.max_file_size)}` : 'Files of any size',
    `${pluralize(plan.max_versions, 'version')} of each file`,
  ]
}
