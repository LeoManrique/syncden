<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import CopyValue from '../CopyValue.svelte'
  import { api, type BillingStatus, type SyncAnswer, type SyncItem } from '../../api.ts'
  import { syncChangedNothing, syncItemLine } from '../../billing.ts'
  import { refusalOf } from '../../write-errors.ts'

  // Stripe as the relay uses it: the key's mode, whether the webhook secret
  // is set and where the webhook endpoint must point, with Sync plans to
  // Stripe, which makes, renames and archives products and prices and lists
  // what it did. One sync runs at a time.
  interface Props {
    status: BillingStatus
    /** Called once a sync ends, so the page reads the status again. */
    onSynced: () => void
  }

  let { status, onSynced }: Props = $props()

  let syncing = $state(false)
  let answer = $state<SyncAnswer | null>(null)
  let error = $state<string | null>(null)
  let notice = $state('')

  let busy = $derived(syncing || status.syncing)
  let locale = navigator.language

  async function sync() {
    syncing = true
    answer = null
    error = null
    notice = ''
    try {
      answer = await api.syncStripe()
      notice = answer.incomplete ? 'The sync was incomplete.' : 'The sync is done.'
    } catch (err) {
      error = refusalOf(err, 'sync the plans to Stripe')
    } finally {
      syncing = false
      onSynced()
    }
  }
</script>

{#snippet items(title: string, list: SyncItem[])}
  {#if list.length > 0}
    <div class="flex flex-col gap-0.5">
      <p class="text-[12px] text-[var(--text-muted)]">{title}</p>
      <ul class="text-[13px] text-[var(--text-secondary)]">
        {#each list as item, i (i)}
          <li>{syncItemLine(item, locale)}</li>
        {/each}
      </ul>
    </div>
  {/if}
{/snippet}

<p class="sr-only" role="status">{notice}</p>

<section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="stripe-title">
  <div class="flex flex-wrap items-center gap-2">
    <h2 id="stripe-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Stripe</h2>
    {#if !status.billing}
      <span class="badge badge-neutral">Off</span>
    {:else if status.mode === 'live'}
      <span class="badge badge-success">Live mode</span>
    {:else}
      <span class="badge badge-warning">{status.mode === 'test' ? 'Test mode' : `${status.mode} mode`}</span>
    {/if}
  </div>

  {#if !status.billing}
    <p class="text-[13px] text-[var(--text-secondary)]">
      Billing is off on this relay: it has no Stripe key, so nothing is sold and every account is on Free or an override.
    </p>
  {:else}
    <p class="text-[13px] text-[var(--text-secondary)]">
      {#if status.webhook_secret_set}
        The webhook secret is set, so the relay verifies and applies Stripe’s events.
      {:else}
        <span class="text-[var(--status-error)]">The webhook secret is not set, so the relay refuses Stripe’s events.</span>
      {/if}
    </p>
    {#if status.webhook_url}
      <dl class="flex flex-col gap-1">
        <CopyValue label="Endpoint" value={status.webhook_url} />
      </dl>
    {/if}
    <div class="flex flex-wrap items-center gap-2">
      <button type="button" class="btn btn-secondary" disabled={busy} onclick={() => void sync()}>
        {#if busy}
          <Icon name="sync" class="w-3.5 h-3.5 animate-spin" />
          Syncing…
        {:else}
          Sync plans to Stripe
        {/if}
      </button>
      {#if status.webhooks_url}
        <a href={status.webhooks_url} target="_blank" rel="noreferrer" class="btn btn-ghost">
          Webhooks in Stripe
          <Icon name="external" class="w-3.5 h-3.5" />
        </a>
      {/if}
    </div>
    {#if error}
      <InlineError message={error} />
    {/if}
    {#if answer}
      <div class="flex flex-col gap-2">
        {#if answer.incomplete}
          <InlineError message="Stripe refused the sync or part of it. What is listed was done; the rest waits for the next sync. Try again in a moment." />
        {/if}
        {#if syncChangedNothing(answer)}
          {#if !answer.incomplete}
            <p class="text-[13px] text-[var(--text-secondary)]">Nothing to change: Stripe already matched the plans.</p>
          {/if}
        {:else}
          {@render items('Created', answer.created)}
          {@render items('Updated', answer.updated)}
          {@render items('Archived, as no longer sold', answer.archived)}
          {@render items('Archived in Stripe’s dashboard, so they no longer sell; add a new price to sell in that currency again', answer.archived_in_stripe)}
        {/if}
      </div>
    {/if}
  {/if}
</section>
