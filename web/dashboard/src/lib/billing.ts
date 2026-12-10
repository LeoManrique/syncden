import { planTitle } from '@syncden/ui/utils/format'
import { isFree, pricedCurrencies, type PlanOffer } from '@syncden/ui/web/plans.ts'
import type { BillingMe, PortalFlow } from './api.ts'
import { formatDate } from './dates.ts'

// How the Plan & billing page reads the plan and its subscription; the plans
// on offer read through the shared `@syncden/ui/web/plans.ts`.

/**
 * The currencies the prices can show in: a subscription bills in one, and
 * its plan changes only to prices in it; anyone else picks among every
 * priced one.
 */
export function currencyChoices(me: BillingMe, plans: PlanOffer[]): string[] {
  return isSubscribed(me) && me.currency !== undefined ? [me.currency] : pricedCurrencies(plans)
}

// Stripe's statuses in which the subscription is the plan the account pays for.
const SUBSCRIBED = new Set(['trialing', 'active', 'past_due', 'unpaid', 'paused', 'incomplete'])

/** Whether the account pays for its plan through a subscription. */
export function isSubscribed(me: BillingMe): boolean {
  return me.has_subscription && SUBSCRIBED.has(me.subscription_status ?? '')
}

/**
 * Whether the subscription's plan can be changed or canceled in the portal:
 * only while it is paid up (or in its trial) and not already set to end.
 * Stripe refuses those flows on a subscription in any other state; its
 * payment method is the way out of those.
 */
export function canChangePlan(me: BillingMe): boolean {
  const status = me.subscription_status ?? ''
  return me.has_subscription && (status === 'active' || status === 'trialing') && me.cancel_at === undefined
}

/** A badge's look: the theme's `badge-<kind>` class. */
export type BadgeKind = 'success' | 'warning' | 'error' | 'neutral'

/** The plan's state: a badge for what is not plain, and the line under the plan's name. */
export interface PlanState {
  badge: { label: string; kind: BadgeKind } | null
  line: string | null
}

/** How the plan's subscription reads, worst first, its dates for a reader in `locale`. */
export function planStateOf(me: BillingMe, locale: string): PlanState {
  const status = me.subscription_status ?? ''
  if (!isSubscribed(me)) return { badge: null, line: null }
  if (status === 'past_due' || status === 'unpaid') {
    return { badge: { label: 'Payment failed', kind: 'error' }, line: 'Update your payment method to keep your plan.' }
  }
  if (status === 'incomplete') {
    return { badge: { label: 'Payment pending', kind: 'warning' }, line: 'Your first payment has not gone through yet.' }
  }
  if (status === 'paused') {
    return { badge: { label: 'Paused', kind: 'warning' }, line: 'Add a payment method to resume your plan.' }
  }
  if (me.cancel_at !== undefined) {
    return { badge: { label: 'Ending', kind: 'warning' }, line: `Ends on ${formatDate(me.cancel_at, locale)}, then you move to Free.` }
  }
  if (status === 'trialing') {
    return {
      badge: { label: 'Trial', kind: 'success' },
      line: me.trial_end !== undefined ? `Trial ends on ${formatDate(me.trial_end, locale)}, then it renews monthly.` : 'Free trial.',
    }
  }
  return {
    badge: null,
    line: me.current_period_end !== undefined ? `Renews on ${formatDate(me.current_period_end, locale)}.` : null,
  }
}

/** What a plan on offer lets the person do. */
export type OfferAction =
  | { kind: 'current' }
  | { kind: 'checkout'; label: string }
  | { kind: 'portal'; flow: PortalFlow; label: string }
  | { kind: 'none' }

/**
 * What choosing `plan` does: nothing for the plan the account is on; for a
 * subscriber, a change in the portal (Free by canceling) while the plan can
 * change, else nothing; for anyone else, Checkout, with the plan's trial
 * while the account has not had one.
 */
export function offerActionOf(plan: PlanOffer, me: BillingMe): OfferAction {
  if (plan.id === me.plan_id) return { kind: 'current' }
  const free = isFree(plan)
  if (isSubscribed(me)) {
    if (!canChangePlan(me)) return { kind: 'none' }
    return free
      ? { kind: 'portal', flow: 'cancel', label: 'Switch to Free' }
      : { kind: 'portal', flow: 'change_plan', label: `Switch to ${planTitle(plan.name, plan.id)}` }
  }
  if (free) return { kind: 'none' }
  if (plan.trial_days > 0 && !me.has_used_trial) return { kind: 'checkout', label: `Start ${plan.trial_days}-day free trial` }
  return { kind: 'checkout', label: `Choose ${planTitle(plan.name, plan.id)}` }
}

/** A share of a limit in whole percent, at most 100; a limit of 0 is full. */
export function usagePercent(used: number, limit: number): number {
  return limit > 0 ? Math.min(100, Math.floor((used / limit) * 100)) : 100
}

/** What the person came back from, read from the page's query. */
export type Return = 'checkout_success' | 'checkout_cancel' | 'portal' | null

export function returnOf(query: Pick<URLSearchParams, 'get'>): Return {
  const checkout = query.get('checkout')
  if (checkout === 'success') return 'checkout_success'
  if (checkout === 'cancel') return 'checkout_cancel'
  return query.get('portal') === 'done' ? 'portal' : null
}
