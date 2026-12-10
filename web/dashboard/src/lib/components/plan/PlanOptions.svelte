<script lang="ts">
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SegmentedPicker from '@syncden/ui/components/SegmentedPicker.svelte'
  import { planTitle } from '@syncden/ui/utils/format'
  import { formatPrice } from '@syncden/ui/web/money.ts'
  import { isFree, planFeatures, plansIn, priceIn } from '@syncden/ui/web/plans.ts'
  import type { BillingMe, PlanOffer } from '../../api.ts'
  import { offerActionOf, type OfferAction } from '../../billing.ts'

  // The plans anyone can take, side by side, priced in the picked currency:
  // what each gives and what choosing it does (the plan the account is on is
  // marked instead). A plan with no price in that currency is left out, Free
  // and the account's own plan aside. `error` says why the last choice did
  // not open, under the heading.
  interface Props {
    plans: PlanOffer[]
    me: BillingMe
    currencies: string[]
    currency: string
    /** The action whose page is being opened, by its label. */
    opening: string | null
    error: string
    onChoose: (plan: PlanOffer, action: Exclude<OfferAction, { kind: 'current' | 'none' }>) => void
  }

  let { plans, me, currencies, currency = $bindable(), opening, error, onChoose }: Props = $props()

  let shown = $derived(plansIn(plans, currency, me.plan_id))
  let currencyOptions = $derived(currencies.map((c) => ({ value: c, label: c.toUpperCase() })))
</script>

<section class="flex flex-col gap-3" aria-labelledby="plans-title">
  <div class="flex items-center justify-between gap-3 flex-wrap">
    <h2 id="plans-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Plans</h2>
    {#if currencies.length > 1}
      <div class="flex items-center gap-2">
        <span id="currency-label" class="text-[12px] text-[var(--text-muted)]">Currency</span>
        <div class="w-32">
          <SegmentedPicker options={currencyOptions} bind:selection={currency} role="radiogroup" labelledBy="currency-label" />
        </div>
      </div>
    {/if}
  </div>

  {#if error}
    <InlineError message={error} />
  {/if}

  {#if shown.length > 0}
    <div class="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-4">
      {#each shown as plan (plan.id)}
        {@const action = offerActionOf(plan, me)}
        {@const price = priceIn(plan, currency)}
        <article
          class="card p-4 flex flex-col gap-3"
          style:border-color={action.kind === 'current' ? 'var(--accent-primary)' : undefined}
          aria-labelledby="plan-{plan.id}"
        >
          <div class="flex items-center justify-between gap-2">
            <h3 id="plan-{plan.id}" class="text-[15px] font-semibold text-[var(--text-primary)]">{planTitle(plan.name, plan.id)}</h3>
            {#if action.kind === 'current'}
              <span class="badge badge-success">Your plan</span>
            {/if}
          </div>
          <p class="text-[13px] text-[var(--text-secondary)]">
            {#if price}
              <span class="text-[22px] font-semibold tracking-tight text-[var(--text-primary)] tabular-nums">{formatPrice(price)}</span> a month
            {:else if isFree(plan)}
              <span class="text-[22px] font-semibold tracking-tight text-[var(--text-primary)]">Free</span>
            {:else}
              No price in this currency
            {/if}
          </p>
          <ul class="flex flex-col gap-1.5 text-[12px] text-[var(--text-secondary)]">
            {#each planFeatures(plan) as feature (feature)}
              <li class="flex items-center gap-2">
                <Icon name="check" class="w-3.5 h-3.5 shrink-0 text-[var(--status-success)]" />
                {feature}
              </li>
            {/each}
          </ul>
          {#if action.kind === 'checkout' || action.kind === 'portal'}
            <button
              type="button"
              class="btn {action.kind === 'checkout' ? 'btn-primary' : 'btn-secondary'} mt-auto"
              disabled={opening !== null}
              aria-busy={opening === action.label}
              onclick={() => onChoose(plan, action)}
            >
              {opening === action.label ? 'Opening…' : action.label}
            </button>
          {/if}
        </article>
      {/each}
    </div>
  {:else if currency !== ''}
    <div class="card">
      <EmptyState icon="card" title="No plans in {currency.toUpperCase()}" description="Pick another currency to see the plans." />
    </div>
  {/if}
</section>
