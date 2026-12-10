<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import { pluralize } from '@syncden/ui/utils/format'
  import { formatPrice } from '@syncden/ui/web/money.ts'
  import type { ConsolePlan, ConsolePrice, PricePhase, StripePriceState } from '../../api.ts'
  import { formatDay, formatWhen } from '../../dates.ts'
  import { priceTimelines } from '../../plans.ts'

  // A plan's prices, one timeline per currency, oldest first: each entry's
  // monthly amount from its start until the next entry's, whether it is
  // past, in force or ahead, its Stripe price and how many subscriptions pay
  // it. Only an entry ahead can be edited or deleted; a retired plan takes
  // no new price.
  interface Props {
    plan: ConsolePlan
    currencies: string[]
    onAdd: () => void
    onEdit: (entry: ConsolePrice) => void
    onDelete: (entry: ConsolePrice) => void
  }

  let { plan, currencies, onAdd, onEdit, onDelete }: Props = $props()

  let timelines = $derived(priceTimelines(plan.prices, currencies))

  const phases: Record<PricePhase, { label: string; badge: string }> = {
    past: { label: 'Ended', badge: 'badge-neutral' },
    current: { label: 'In force', badge: 'badge-success' },
    future: { label: 'Ahead', badge: 'badge-warning' },
  }

  const stripeStates: Record<StripePriceState, string> = {
    created: 'Price in Stripe',
    missing: 'No Stripe price yet: billing is off',
    archived: 'Stripe price archived',
  }
</script>

<section class="card overflow-hidden" aria-labelledby="prices-title">
  <div class="px-4 pt-3.5 pb-2.5 border-b border-[var(--surface-border)] flex items-center gap-3">
    <div class="flex-1 min-w-0 flex flex-col">
      <h2 id="prices-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Prices</h2>
      <p class="text-[12px] text-[var(--text-muted)]">
        Monthly. A price runs from its start until the next one. Subscribers keep the price they signed up at.
      </p>
    </div>
    {#if !plan.retired}
      <button type="button" class="btn btn-secondary shrink-0" onclick={onAdd}>
        <Icon name="plus" class="w-3.5 h-3.5" />
        Add price
      </button>
    {/if}
  </div>

  {#each timelines as timeline (timeline.currency)}
    <div class="border-b border-[var(--surface-border)] last:border-b-0">
      <h3 class="px-4 pt-3 text-[12px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">{timeline.currency}</h3>
      <ol class="divide-y divide-[var(--surface-border)]">
        {#each timeline.entries as entry (entry.id)}
          {@const phase = phases[entry.phase]}
          <li class="px-4 py-3 flex flex-wrap items-center gap-x-3 gap-y-1.5">
            <div class="min-w-0 flex-1 flex flex-col gap-0.5">
              <span class="flex items-center gap-2">
                <span class="text-[14px] font-semibold tabular-nums text-[var(--text-primary)]">{formatPrice(entry)}</span>
                <span class="badge {phase.badge}">{phase.label}</span>
              </span>
              <span class="text-[12px] text-[var(--text-secondary)]">
                From <time datetime={entry.starts_at} title={formatWhen(entry.starts_at, navigator.language)}>{formatDay(entry.starts_at, navigator.language)}</time>
                · {pluralize(entry.subscribers, 'subscriber')}
              </span>
              <span class="text-[11px] text-[var(--text-muted)]">{stripeStates[entry.stripe]}</span>
            </div>
            {#if entry.phase === 'future'}
              <div class="shrink-0 flex gap-2">
                {#if !plan.retired}
                  <button type="button" class="btn btn-secondary" onclick={() => onEdit(entry)}>Edit</button>
                {/if}
                <button type="button" class="btn btn-ghost" onclick={() => onDelete(entry)}>Delete</button>
              </div>
            {/if}
          </li>
        {/each}
      </ol>
    </div>
  {:else}
    <EmptyState
      icon="card"
      title="No price yet"
      description={plan.retired ? 'This plan is retired.' : 'Add a price so people can buy this plan.'}
    />
  {/each}
</section>
