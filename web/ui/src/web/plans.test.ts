import { expect, test } from 'vitest'
import { localCurrency, pickCurrency, planFeatures, plansIn, pricedCurrencies, type PlanOffer } from './plans.ts'

function offer(fields: Partial<PlanOffer>): PlanOffer {
  return {
    id: 'pro',
    name: 'Pro',
    description: '',
    storage_bytes: 100 * 1024 ** 3,
    max_devices: 20,
    max_file_size: 5 * 1024 ** 3,
    max_versions: 10,
    trial_days: 14,
    sort_order: 1,
    prices: [
      { currency: 'usd', amount_cents: 299 },
      { currency: 'eur', amount_cents: 300 },
    ],
    ...fields,
  }
}

const free = offer({ id: 'free', name: 'Free', trial_days: 0, sort_order: 0, prices: null })

test('the priced currencies are each named once, in code order', () => {
  expect(pricedCurrencies([free, offer({}), offer({ id: 'team' })])).toEqual(['eur', 'usd'])
})

test('a reader in the euro area pays in euros', () => {
  expect(localCurrency('de-DE')).toBe('eur')
})

test('a reader elsewhere pays in dollars', () => {
  expect(localCurrency('en-US')).toBe('usd')
})

test('a language with no region reads as its likeliest one', () => {
  expect(localCurrency('fr')).toBe('eur')
})

test('a currency picked before stays while it is priced', () => {
  expect(pickCurrency('usd', 'eur', ['eur', 'usd'])).toBe('usd')
})

test('a currency picked before that is no longer priced gives way to the local one', () => {
  expect(pickCurrency('gbp', 'eur', ['eur', 'usd'])).toBe('eur')
})

test('a local currency without prices gives way to the first priced', () => {
  expect(pickCurrency(null, 'gbp', ['eur', 'usd'])).toBe('eur')
})

test('nothing priced picks no currency', () => {
  expect(pickCurrency(null, 'eur', [])).toBeNull()
})

test('a plan lists its storage, devices, file size and versions', () => {
  expect(planFeatures(offer({}))).toEqual(['100 GB of storage', '20 devices', 'Files up to 5 GB', '10 versions of each file'])
})

test('a plan without a file size limit says so', () => {
  expect(planFeatures(offer({ max_file_size: 0 }))[2]).toBe('Files of any size')
})

test('a reader paying in a currency sees the free plans and those priced in it, in order', () => {
  const team = offer({ id: 'team', sort_order: 2, prices: [{ currency: 'usd', amount_cents: 799 }] })
  expect(plansIn([team, offer({}), free], 'eur').map((p) => p.id)).toEqual(['free', 'pro'])
  expect(plansIn([team, offer({}), free], 'usd').map((p) => p.id)).toEqual(['free', 'pro', 'team'])
})

test('a free plan with an empty price list is free', () => {
  expect(plansIn([offer({ id: 'free', prices: [] })], 'gbp').map((p) => p.id)).toEqual(['free'])
})

test('the plan an account is on stays among them whatever its prices', () => {
  const team = offer({ id: 'team', sort_order: 2, prices: [{ currency: 'usd', amount_cents: 799 }] })
  expect(plansIn([team, offer({}), free], 'eur', 'team').map((p) => p.id)).toEqual(['free', 'pro', 'team'])
})
