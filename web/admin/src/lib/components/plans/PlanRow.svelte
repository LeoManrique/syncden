<script lang="ts">
  import { resolve } from '$app/paths'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { pluralize } from '@syncden/ui/utils/format'
  import type { ConsolePlan } from '../../api.ts'
  import { planSummary, priceLine } from '../../plans.ts'

  // One plan of the Plans list, linking to its page: its name and marks, its
  // limits, its prices in force and next, how many accounts are on it, and
  // the buttons that move it up or down the display order.
  interface Props {
    plan: ConsolePlan
    currencies: string[]
    /** Whether it can move up or down, and whether a move is out. */
    canMoveUp: boolean
    canMoveDown: boolean
    moving: boolean
    onMove: (step: -1 | 1) => void
  }

  let { plan, currencies, canMoveUp, canMoveDown, moving, onMove }: Props = $props()

  let prices = $derived(plan.free ? 'Free, with no price' : priceLine(plan.prices, currencies, navigator.language) || 'No price yet')
</script>

<li class="px-4 py-3 flex items-center gap-3">
  <a href={resolve('/plans/[id]', { id: plan.id })} class="group min-w-0 flex-1 flex flex-col gap-0.5">
    <span class="flex items-center gap-2 min-w-0">
      <span class="truncate text-[14px] font-semibold text-[var(--text-primary)] group-hover:text-[var(--accent-primary)]">{plan.name}</span>
      {#if plan.retired}
        <span class="badge badge-neutral shrink-0">Retired</span>
      {:else if !plan.listed}
        <span class="badge badge-neutral shrink-0">Hidden</span>
      {/if}
    </span>
    <span class="text-[12px] text-[var(--text-secondary)] break-words">{planSummary(plan)}</span>
    <span class="text-[12px] text-[var(--text-muted)] break-words">{prices}</span>
  </a>
  <span class="shrink-0 text-[12px] tabular-nums text-[var(--text-muted)] phone:hidden">{pluralize(plan.users, 'account')}</span>
  <span class="shrink-0 flex flex-col">
    {#each [{ step: -1, icon: 'chevron-up', label: 'Move up', can: canMoveUp }, { step: 1, icon: 'chevron-down', label: 'Move down', can: canMoveDown }] as const as move (move.step)}
      <button
        type="button"
        id="move-{move.step < 0 ? 'up' : 'down'}-{plan.id}"
        class="w-7 h-6 flex items-center justify-center rounded-[6px] text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] disabled:opacity-30 disabled:hover:bg-transparent"
        aria-label="{move.label}: {plan.name}"
        title={move.label}
        disabled={!move.can || moving}
        onclick={() => onMove(move.step)}
      >
        <Icon name={move.icon} class="w-3.5 h-3.5" />
      </button>
    {/each}
  </span>
</li>
