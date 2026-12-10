import { expect, test } from 'vitest'
import type { BillingMe, PlanOffer } from './api.ts'
import {
  currencyChoices,
  isSubscribed,
  offerActionOf,
  planStateOf,
  returnOf,
  usagePercent,
} from './billing.ts'
import { formatDate } from './dates.ts'

const A_DATE = 1_790_000_000

function me(fields: Partial<BillingMe>): BillingMe {
  return {
    plan_id: 'free',
    plan_name: 'Free',
    has_used_trial: false,
    has_stripe_customer: false,
    has_subscription: false,
    storage_bytes_used: 0,
    storage_bytes_quota: 2 * 1024 ** 3,
    devices_used: 1,
    devices_quota: 10,
    max_file_size: 0,
    ...fields,
  }
}

function subscriber(fields: Partial<BillingMe>): BillingMe {
  return me({
    plan_id: 'pro',
    plan_name: 'Pro',
    subscription_status: 'active',
    has_stripe_customer: true,
    has_subscription: true,
    current_period_end: A_DATE,
    ...fields,
  })
}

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

const free = offer({ id: 'free', name: 'Free', trial_days: 0, prices: null })

test('a free account has no subscription to describe', () => {
  expect(planStateOf(me({}), 'en-US')).toEqual({ badge: null, line: null })
})

test('an active subscription says when it renews', () => {
  expect(planStateOf(subscriber({}), 'en-US')).toEqual({ badge: null, line: `Renews on ${formatDate(A_DATE, 'en-US')}.` })
})

test('a subscription set to end is marked as ending', () => {
  expect(planStateOf(subscriber({ cancel_at: A_DATE }), 'en-US').badge?.label).toBe('Ending')
})

test('a subscription set to end says when, and that Free follows', () => {
  expect(planStateOf(subscriber({ cancel_at: A_DATE }), 'en-US').line).toBe(`Ends on ${formatDate(A_DATE, 'en-US')}, then you move to Free.`)
})

test('a trial is marked as one', () => {
  expect(planStateOf(subscriber({ subscription_status: 'trialing', trial_end: A_DATE }), 'en-US').badge?.label).toBe('Trial')
})

test('a trial says when it ends', () => {
  expect(planStateOf(subscriber({ subscription_status: 'trialing', trial_end: A_DATE }), 'en-US').line).toBe(
    `Trial ends on ${formatDate(A_DATE, 'en-US')}, then it renews monthly.`,
  )
})

test('a failed payment comes before an end', () => {
  expect(planStateOf(subscriber({ subscription_status: 'past_due', cancel_at: A_DATE }), 'en-US').badge).toEqual({
    label: 'Payment failed',
    kind: 'error',
  })
})

test('a canceled subscription is described as none', () => {
  expect(planStateOf(me({ subscription_status: 'canceled', has_stripe_customer: true }), 'en-US')).toEqual({ badge: null, line: null })
})

test('the plan the account is on is current', () => {
  expect(offerActionOf(offer({}), subscriber({}))).toEqual({ kind: 'current' })
})

test('a free account starts the plan trial it has not had', () => {
  expect(offerActionOf(offer({}), me({}))).toEqual({ kind: 'checkout', label: 'Start 14-day free trial' })
})

test('a free account that had its trial chooses the plan', () => {
  expect(offerActionOf(offer({}), me({ has_used_trial: true }))).toEqual({ kind: 'checkout', label: 'Choose Pro' })
})

test('a subscriber switches plans in the portal', () => {
  expect(offerActionOf(offer({ id: 'team', name: 'Team' }), subscriber({}))).toEqual({
    kind: 'portal',
    flow: 'change_plan',
    label: 'Switch to Team',
  })
})

test('a subscriber returns to Free by canceling', () => {
  expect(offerActionOf(free, subscriber({}))).toEqual({ kind: 'portal', flow: 'cancel', label: 'Switch to Free' })
})

test('a subscription already ending offers no way to Free', () => {
  expect(offerActionOf(free, subscriber({ cancel_at: A_DATE }))).toEqual({ kind: 'none' })
})

test('usage is a whole share of the limit', () => {
  expect(usagePercent(1, 3)).toBe(33)
})

test('usage past the limit reads as full', () => {
  expect(usagePercent(5, 4)).toBe(100)
})

test('a limit of 0 is full', () => {
  expect(usagePercent(0, 0)).toBe(100)
})

test('coming back from a finished Checkout', () => {
  expect(returnOf(new URLSearchParams('checkout=success'))).toBe('checkout_success')
})

test('coming back from a left Checkout', () => {
  expect(returnOf(new URLSearchParams('checkout=cancel'))).toBe('checkout_cancel')
})

test('coming back from the portal', () => {
  expect(returnOf(new URLSearchParams('portal=done'))).toBe('portal')
})

test('arriving on the page comes back from nothing', () => {
  expect(returnOf(new URLSearchParams(''))).toBeNull()
})

test('a subscriber sees prices only in the currency their subscription bills in', () => {
  expect(currencyChoices(subscriber({ currency: 'usd' }), [offer({})])).toEqual(['usd'])
})

test('anyone else picks among the priced currencies', () => {
  expect(currencyChoices(me({}), [offer({})])).toEqual(['eur', 'usd'])
})

test('a status without a linked subscription is not one', () => {
  expect(isSubscribed(me({ subscription_status: 'active' }))).toBe(false)
})

test('a failed payment says how to keep the plan', () => {
  expect(planStateOf(subscriber({ subscription_status: 'past_due' }), 'en-US').line).toBe('Update your payment method to keep your plan.')
})

test('an unpaid subscription reads as a failed payment', () => {
  expect(planStateOf(subscriber({ subscription_status: 'unpaid' }), 'en-US').badge?.label).toBe('Payment failed')
})

test('a first payment not through yet is pending', () => {
  expect(planStateOf(subscriber({ subscription_status: 'incomplete' }), 'en-US').badge?.label).toBe('Payment pending')
})

test('a paused subscription is marked as paused', () => {
  expect(planStateOf(subscriber({ subscription_status: 'paused' }), 'en-US').badge?.label).toBe('Paused')
})

test('a trial without its end still reads as a trial', () => {
  expect(planStateOf(subscriber({ subscription_status: 'trialing' }), 'en-US').line).toBe('Free trial.')
})

test('a subscription already ending offers no plan change', () => {
  expect(offerActionOf(offer({ id: 'team', name: 'Team' }), subscriber({ cancel_at: A_DATE }))).toEqual({ kind: 'none' })
})

test('a subscription past due offers no plan change', () => {
  expect(offerActionOf(offer({ id: 'team', name: 'Team' }), subscriber({ subscription_status: 'past_due' }))).toEqual({ kind: 'none' })
})

test('a free account is not offered Free', () => {
  expect(offerActionOf(free, me({ plan_id: 'pro' }))).toEqual({ kind: 'none' })
})

test('an account given a plan without a subscription checks out another', () => {
  expect(offerActionOf(offer({ id: 'team', name: 'Team' }), me({ plan_id: 'pro', has_used_trial: true }))).toEqual({
    kind: 'checkout',
    label: 'Choose Team',
  })
})

test('an unknown return reads as none', () => {
  expect(returnOf(new URLSearchParams('checkout=maybe'))).toBeNull()
})
