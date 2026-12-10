import { queryString, type EventOutcome, type EventsQuery, type ReconcileRun, type SyncAnswer, type SyncItem, type WebhookEvent } from './api.ts'
import { formatDay } from './dates.ts'

// How the Billing page reads Stripe's webhook events, a sync to Stripe and
// the reconcile's runs.

/** The outcomes, in the order the filter offers them, each as the page names it. */
export const eventOutcomes: { value: EventOutcome; label: string }[] = [
  { value: 'applied', label: 'Applied' },
  { value: 'ignored', label: 'Ignored' },
  { value: 'no_user', label: 'No matching user' },
  { value: 'failed', label: 'Failed' },
]

/** An outcome in words; one this console does not know reads as sent. */
export function outcomeLabel(outcome: string): string {
  return eventOutcomes.find((o) => o.value === outcome)?.label ?? outcome
}

/** The badge an outcome wears: a failure is an error, an event no account matched a warning. */
export function outcomeBadge(outcome: string): string {
  switch (outcome) {
    case 'applied':
      return 'badge-success'
    case 'no_user':
      return 'badge-warning'
    case 'failed':
      return 'badge-error'
    default:
      return 'badge-neutral'
  }
}

const EVENT_TYPES: Record<string, string> = {
  'checkout.session.completed': 'Checkout completed',
  'customer.subscription.created': 'Subscription created',
  'customer.subscription.updated': 'Subscription updated',
  'customer.subscription.deleted': 'Subscription ended',
  'invoice.payment_succeeded': 'Payment succeeded',
  'invoice.payment_failed': 'Payment failed',
}

/** A Stripe event type in words; one this console does not know reads as sent. */
export function eventTypeLabel(type: string): string {
  return EVENT_TYPES[type] ?? type
}

const REASONS: Record<string, string> = {
  unhandled_type: 'Syncden doesn’t act on this type of event.',
  not_current_subscription: 'It is about a subscription the account no longer has.',
  no_subscription: 'The Checkout made no subscription.',
  no_subscription_linked: 'The account has no subscription linked.',
  unknown_customer: 'No account is linked to this Stripe customer.',
  customer_deleted: 'The customer was deleted with its account, so nothing of the event was kept but its type.',
  malformed_event: 'Syncden couldn’t read the event.',
  unknown_price: 'The subscription is on a price no plan has.',
  stripe_failed: 'A request to Stripe failed while applying it.',
  relay_failed: 'Syncden failed to apply it.',
}

/** Why an event was ignored, matched no account or failed, as a sentence; "" for none or a reason this console does not know. */
export function reasonOf(event: WebhookEvent): string {
  return event.reason ? (REASONS[event.reason] ?? '') : ''
}

/** Whether the console words the event's reason, so Details need not show its code. */
export function isKnownReason(event: WebhookEvent): boolean {
  return !event.reason || Object.hasOwn(REASONS, event.reason)
}

/** The webhook events' filters, as the page's address keeps them. */
export interface EventFilterValues {
  outcome: EventOutcome | ''
  type: string
  /** An account id (a user page's link). */
  user: string
}

export const noEventFilters: EventFilterValues = { outcome: '', type: '', user: '' }

/** The filters in an address's query; an outcome that is not one filters nothing. */
export function eventFiltersFrom(params: Pick<URLSearchParams, 'get'>): EventFilterValues {
  const outcome = params.get('outcome') ?? ''
  return {
    outcome: eventOutcomes.some((o) => o.value === outcome) ? (outcome as EventOutcome) : '',
    type: params.get('type') ?? '',
    user: params.get('user') ?? '',
  }
}

/** The address query that keeps the filters set, or "" when none is. */
export function eventSearchFor(values: EventFilterValues): string {
  return queryString(values)
}

export function isEventFiltered(values: EventFilterValues): boolean {
  return values.outcome !== '' || values.type !== '' || values.user !== ''
}

/** The relay's query for the filters' first page. */
export function eventQueryFor(values: EventFilterValues): EventsQuery {
  return { ...values }
}

/** One thing a sync did, as a line: "Pro’s product", "Pro’s EUR price from 1 Nov 2026". */
export function syncItemLine(item: SyncItem, locale: string): string {
  if (item.kind === 'product') return `${item.plan.name}’s product`
  const currency = item.currency ? `${item.currency.toUpperCase()} ` : ''
  const from = item.starts_at ? ` from ${formatDay(item.starts_at, locale)}` : ''
  return `${item.plan.name}’s ${currency}price${from}`
}

/** Whether a sync changed nothing in Stripe and found nothing archived there. */
export function syncChangedNothing(answer: SyncAnswer): boolean {
  return answer.created.length + answer.updated.length + answer.archived.length + answer.archived_in_stripe.length === 0
}

const RUN_ERRORS: Record<string, string> = {
  list_failed: 'It stopped: Stripe’s list of subscriptions couldn’t be read.',
  timed_out: 'It ran out of time and stopped. The next run starts over.',
  interrupted: 'The relay stopped while it ran.',
}

/** Why a run stopped short, as a sentence; "" for a run that didn't. */
export function runErrorOf(run: ReconcileRun): string {
  if (!run.error) return ''
  return RUN_ERRORS[run.error] ?? `It stopped short (${run.error}).`
}

/** What a finished run did: "Checked 12 accounts, corrected 1, failed for 0." */
export function runTally(run: ReconcileRun): string {
  const accounts = run.users_checked === 1 ? 'account' : 'accounts'
  return `Checked ${run.users_checked} ${accounts}, corrected ${run.users_changed}, failed for ${run.users_failed}.`
}

/** Who started a run. */
export function runTrigger(run: ReconcileRun): string {
  return run.trigger === 'operator' ? `Run by ${run.started_by || 'an operator'}` : 'Scheduled'
}
