<script lang="ts">
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import ProgressBar from '@syncden/ui/components/ProgressBar.svelte'
  import { ContractPolicy } from '@syncden/ui/contract/policy'
  import { formatSize, planTitle } from '@syncden/ui/utils/format'
  import type { BillingMe, PortalFlow } from '../../api.ts'
  import { canChangePlan, isSubscribed, planStateOf, usagePercent } from '../../billing.ts'

  // The account's plan: its name and state, how much of it is used, and the
  // billing actions, each opening its page of the Stripe portal. `opening`
  // names the action being opened, by its label, and every other waits;
  // `error` says why the last one did not open.
  interface Props {
    me: BillingMe
    opening: string | null
    error: string
    onPortal: (flow: PortalFlow, label: string) => void
  }

  let { me, opening, error, onPortal }: Props = $props()

  let state = $derived(planStateOf(me, navigator.language))
  let subscribed = $derived(isSubscribed(me))
  let meters = $derived([
    {
      label: 'Storage',
      value: `${formatSize(me.storage_bytes_used)} of ${formatSize(me.storage_bytes_quota)}`,
      percent: usagePercent(me.storage_bytes_used, me.storage_bytes_quota),
    },
    {
      label: 'Devices',
      value: `${me.devices_used} of ${me.devices_quota}`,
      percent: usagePercent(me.devices_used, me.devices_quota),
    },
  ])
</script>

{#snippet action(flow: PortalFlow, label: string, primary = false)}
  <button
    type="button"
    class="btn {primary ? 'btn-primary' : 'btn-secondary'}"
    disabled={opening !== null}
    aria-busy={opening === label}
    onclick={() => onPortal(flow, label)}
  >
    {opening === label ? 'Opening…' : label}
  </button>
{/snippet}

<section class="card p-5 phone:p-4 flex flex-col gap-4" aria-labelledby="current-plan-title">
  <div class="flex flex-col gap-1">
    <p class="text-[12px] font-medium uppercase tracking-wide text-[var(--text-muted)]">Your plan</p>
    <div class="flex items-center gap-2 flex-wrap">
      <h2 id="current-plan-title" class="text-[22px] font-semibold tracking-tight text-[var(--text-primary)]">
        {planTitle(me.plan_name, me.plan_id)}
      </h2>
      {#if state.badge}
        <span class="badge badge-{state.badge.kind}">{state.badge.label}</span>
      {/if}
    </div>
    {#if state.line}
      <p class="text-[13px] text-[var(--text-secondary)]">{state.line}</p>
    {/if}
  </div>

  <div class="grid grid-cols-2 phone:grid-cols-1 gap-4">
    {#each meters as meter (meter.label)}
      <div class="flex flex-col gap-1.5">
        <div class="flex items-baseline justify-between gap-2 text-[12px]">
          <span class="text-[var(--text-muted)]">{meter.label}</span>
          <span class="tabular-nums text-[var(--text-secondary)]">{meter.value}</span>
        </div>
        <ProgressBar percent={meter.percent} warning={meter.percent >= ContractPolicy.storageWarningPercent} />
      </div>
    {/each}
  </div>
  <p class="text-[12px] text-[var(--text-muted)]">
    Largest file: <span class="text-[var(--text-secondary)]">{me.max_file_size > 0 ? formatSize(me.max_file_size) : 'no limit'}</span>
  </p>

  {#if me.has_stripe_customer}
    <div class="flex flex-col gap-3 pt-4 border-t border-[var(--surface-border)] -mx-5 px-5 phone:-mx-4 phone:px-4">
      {#if error}
        <InlineError message={error} />
      {/if}
      <div class="flex flex-wrap gap-2">
        {#if subscribed}
          {@render action('payment_method', 'Update payment method', state.badge?.kind === 'error')}
        {/if}
        {@render action('', 'Invoices')}
        {#if canChangePlan(me)}
          {@render action('cancel', 'Cancel plan')}
        {:else if subscribed && me.cancel_at !== undefined}
          {@render action('', 'Keep my plan')}
        {/if}
      </div>
    </div>
  {/if}
</section>
