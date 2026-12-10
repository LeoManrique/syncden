import { expect, test } from 'vitest'
import { formatPrice } from './money.ts'

test('a whole price reads without cents', () => {
  expect(formatPrice({ currency: 'eur', amount_cents: 300 })).toBe('€3')
})

test('a price with cents reads with them', () => {
  expect(formatPrice({ currency: 'usd', amount_cents: 299 })).toBe('$2.99')
})
