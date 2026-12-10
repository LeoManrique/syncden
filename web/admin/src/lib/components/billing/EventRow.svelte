<script lang="ts">
  import { resolve } from '$app/paths'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import CopyValue from '../CopyValue.svelte'
  import { api, type WebhookEvent } from '../../api.ts'
  import { eventTypeLabel, isKnownReason, outcomeBadge, outcomeLabel, reasonOf } from '../../billing.ts'
  import { formatWhen } from '../../dates.ts'
  import { sessionEnded } from '../../session.svelte.ts'

  // One Stripe webhook event: what it was, what the relay did with it and
  // why, its account and when it arrived, with its ids and links under
  // Details. The payload loads only when asked for, and the relay audits
  // each opening.
  interface Props {
    event: WebhookEvent
    /** Whether to name the account the event was about. */
    showUser?: boolean
  }

  let { event, showUser = true }: Props = $props()

  let payload = $state<string | null>(null)
  let loadingPayload = $state(false)
  let payloadError = $state<string | null>(null)

  let reason = $derived(reasonOf(event))
  let knownType = $derived(eventTypeLabel(event.type) !== event.type)

  async function showPayload() {
    loadingPayload = true
    payloadError = null
    try {
      const answer = await api.event(event.id)
      payload = JSON.stringify(answer.payload, null, 2)
    } catch (err) {
      if (await sessionEnded(err)) return
      payloadError = 'Couldn’t load the payload. Try again.'
    } finally {
      loadingPayload = false
    }
  }
</script>

<li class="px-4 py-3 flex flex-col gap-1.5">
  <div class="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
    <span class="flex flex-wrap items-center gap-2 min-w-0">
      <span class="text-[13px] font-medium text-[var(--text-primary)]">{eventTypeLabel(event.type)}</span>
      <span class="badge {outcomeBadge(event.outcome)}">{outcomeLabel(event.outcome)}</span>
    </span>
    <time datetime={event.received_at} class="text-[12px] text-[var(--text-muted)] tabular-nums">{formatWhen(event.received_at, navigator.language)}</time>
  </div>
  {#if (showUser && event.user) || event.attempts > 1}
    <p class="text-[12px] text-[var(--text-secondary)] [overflow-wrap:anywhere]">
      {#if showUser && event.user}
        <a href={resolve('/users/[id]', { id: event.user.id })} class="text-[var(--accent-primary)] hover:underline">{event.user.email || 'An account'}</a>
      {/if}
      {#if event.attempts > 1}
        <span class="text-[var(--text-muted)]">{showUser && event.user ? '· ' : ''}{event.attempts} attempts, the last {formatWhen(event.last_attempt_at, navigator.language)}</span>
      {/if}
    </p>
  {/if}
  {#if reason}
    <p class="text-[12px] {event.outcome === 'failed' ? 'text-[var(--status-error)]' : 'text-[var(--text-muted)]'}">
      {reason}{event.outcome === 'failed' ? ' Stripe sends it again for up to three days.' : ''}
    </p>
  {/if}
  <details class="group">
    <summary class="w-fit cursor-pointer text-[12px] text-[var(--accent-primary)] select-none">Details</summary>
    <div class="mt-2 flex flex-col gap-2">
      <dl class="flex flex-col gap-1">
        <CopyValue label="Event" value={event.id} />
        {#if !knownType}
          <CopyValue label="Type" value={event.type} />
        {/if}
        {#if event.customer_id}
          <CopyValue label="Customer" value={event.customer_id} />
        {/if}
        {#if event.user}
          <CopyValue label="User id" value={event.user.id} />
        {/if}
        {#if event.reason && !isKnownReason(event)}
          <CopyValue label="Reason" value={event.reason} />
        {/if}
      </dl>
      {#if event.detail}
        <p class="text-[12px] font-mono text-[var(--text-secondary)] [overflow-wrap:anywhere] select-text">{event.detail}</p>
      {/if}
      <div class="flex flex-wrap items-center gap-2">
        {#if payload === null}
          <button type="button" class="btn btn-secondary" disabled={loadingPayload} onclick={() => void showPayload()}>
            {loadingPayload ? 'Loading…' : 'Show payload'}
          </button>
        {/if}
        {#if event.stripe_url}
          <a href={event.stripe_url} target="_blank" rel="noreferrer" class="btn btn-ghost">
            Event in Stripe
            <Icon name="external" class="w-3.5 h-3.5" />
          </a>
        {/if}
        {#if event.customer_url}
          <a href={event.customer_url} target="_blank" rel="noreferrer" class="btn btn-ghost">
            Customer in Stripe
            <Icon name="external" class="w-3.5 h-3.5" />
          </a>
        {/if}
      </div>
      {#if payloadError}
        <InlineError message={payloadError} />
      {/if}
      {#if payload !== null}
        <div class="min-w-0">
          <p class="text-[11px] text-[var(--text-muted)]">Payload, as Stripe sent it. Opening it is in the audit log.</p>
          <pre
            class="mt-1 p-2 max-h-[420px] overflow-auto rounded-[6px] bg-[var(--bg-primary)] border border-[var(--surface-border)] text-[11px] font-mono select-text">{payload}</pre>
        </div>
      {/if}
    </div>
  </details>
</li>
