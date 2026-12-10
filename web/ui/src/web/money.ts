// Money as the web apps show it. Plans are priced monthly in minor units
// (cents), in a currency the relay supports.

/** A monthly price in one currency. */
export interface PlanPrice {
  /** An ISO 4217 code in lower case: `eur`, `usd`. */
  currency: string
  amount_cents: number
}

/** `price` as money: "€3", "$2.99". */
export function formatPrice(price: PlanPrice): string {
  return new Intl.NumberFormat('en', {
    style: 'currency',
    currency: price.currency.toUpperCase(),
    minimumFractionDigits: price.amount_cents % 100 === 0 ? 0 : 2,
  }).format(price.amount_cents / 100)
}
