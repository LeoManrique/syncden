<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatTimeAgo } from '@syncden/ui/utils/format'
  import { api, type BillingStatus } from '../../api.ts'
  import { runErrorOf, runTally, runTrigger } from '../../billing.ts'
  import { formatWhen } from '../../dates.ts'
  import { refusalOf } from '../../write-errors.ts'

  // The daily reconcile: it reads every subscription from Stripe and
  // corrects the accounts a missed webhook left out of step, each correction
  // in the audit log. The card shows the last run, when the next is due and
  // Run now; the page reads the status again while a run is under way, and
  // the end of a run is announced.
  interface Props {
    status: BillingStatus
    /** Reads the status again. */
    onRefresh: () => Promise<void>
  }

  let { status, onRefresh }: Props = $props()

  let starting = $state(false)
  let error = $state<string | null>(null)
  let notice = $state('')

  let reconcile = $derived(status.reconcile)
  let last = $derived(reconcile.last_run)
  let locale = navigator.language

  // Whether a run was under way at the last status, to tell its end.
  let wasRunning = false
  $effect(() => {
    const running = reconcile.running
    if (wasRunning && !running) notice = 'The reconcile finished.'
    wasRunning = running
  })

  async function runNow() {
    starting = true
    error = null
    try {
      await api.reconcile()
      notice = 'The reconcile started.'
    } catch (err) {
      error = refusalOf(err, 'start the reconcile')
    } finally {
      await onRefresh()
      starting = false
    }
  }
</script>

<p class="sr-only" role="status">{notice}</p>

<section id="reconcile" class="card p-5 phone:p-4 flex flex-col gap-3 scroll-mt-4" aria-labelledby="reconcile-title">
  <div class="flex flex-wrap items-center gap-2">
    <h2 id="reconcile-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Daily reconcile</h2>
    {#if reconcile.running}
      <span class="badge badge-neutral">Running</span>
    {/if}
  </div>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Reads every subscription from Stripe and corrects the accounts a missed webhook left out of step. Each correction is in the audit log.
  </p>

  {#if !status.billing}
    <p class="text-[12px] text-[var(--text-muted)]">Billing is off on this relay, so there is nothing to reconcile.</p>
  {:else}
    {#if last}
      <div class="flex flex-col gap-0.5">
        <p class="text-[13px] text-[var(--text-primary)]">
          Last run <time datetime={last.started_at} title={formatWhen(last.started_at, locale)}
            >{formatTimeAgo(last.started_at, tickStore.now).label}</time
          >
          <span class="text-[var(--text-muted)]">· {runTrigger(last)}</span>
        </p>
        {#if last.finished_at}
          <p class="text-[13px] text-[var(--text-secondary)] tabular-nums">{runTally(last)}</p>
        {:else}
          <p class="text-[13px] text-[var(--text-secondary)]">Under way.</p>
        {/if}
        {#if runErrorOf(last)}
          <p class="text-[13px] text-[var(--status-error)]">{runErrorOf(last)}</p>
        {/if}
      </div>
    {:else}
      <p class="text-[13px] text-[var(--text-secondary)]">It hasn’t run yet.</p>
    {/if}
    {#if reconcile.next_at && !reconcile.running}
      <p class="text-[12px] text-[var(--text-muted)]">
        Next run <time datetime={reconcile.next_at}>{formatWhen(reconcile.next_at, locale)}</time>
      </p>
    {/if}
    <div class="flex flex-wrap items-center gap-2">
      <button type="button" class="btn btn-secondary" disabled={starting || reconcile.running} onclick={() => void runNow()}>
        {#if starting || reconcile.running}
          <Icon name="sync" class="w-3.5 h-3.5 animate-spin" />
          Running…
        {:else}
          Run now
        {/if}
      </button>
    </div>
    {#if error}
      <InlineError message={error} />
    {/if}
  {/if}
</section>
