<script lang="ts">
  import { untrack } from 'svelte'
  import { resolve } from '$app/paths'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import AuditRow from '../audit/AuditRow.svelte'
  import EventRow from '../billing/EventRow.svelte'
  import { api } from '../../api.ts'
  import { sessionEnded } from '../../session.svelte.ts'

  // An account's timeline: its latest Stripe events and the actions on it,
  // an operator's or the relay's, newest first. The Billing page's events
  // and the audit log, each filtered to the account, hold the older ones.
  interface Props {
    userId: string
    /** Bumped by the page after a change it made, so the timeline reads it. */
    version: number
  }

  let { userId, version }: Props = $props()

  const timeline = new Loader(() => api.timeline(userId), sessionEnded)

  // Only `version` reruns it: refresh reads the loaded data, which each
  // answer replaces.
  $effect(() => {
    void version
    untrack(() => void timeline.refresh())
  })

  let filter = $derived(encodeURIComponent(userId))
</script>

{#if timeline.failure}
  <LoadFailed failure={timeline.failure} what="The timeline" onRetry={() => void timeline.load()} />
{:else if timeline.data}
  <section class="card overflow-hidden" aria-labelledby="timeline-title">
    <div class="px-4 pt-3.5 pb-2.5 border-b border-[var(--surface-border)]">
      <h2 id="timeline-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Timeline</h2>
      <p class="text-xs text-[var(--text-muted)] mt-0.5">Stripe’s events about the account and the actions on it.</p>
    </div>
    {#if timeline.data.items.length === 0}
      <EmptyState icon="history" title="Nothing yet" description="Stripe events and changes to the account show up here." />
    {:else}
      <ol class="divide-y divide-[var(--surface-border)]">
        {#each timeline.data.items as item (item.kind === 'event' ? `e:${item.event.id}` : `a:${item.entry.id}`)}
          {#if item.kind === 'event'}
            <EventRow event={item.event} showUser={false} />
          {:else}
            <AuditRow entry={item.entry} showUser={false} />
          {/if}
        {/each}
      </ol>
    {/if}
    <div class="px-4 py-3 border-t border-[var(--surface-border)] flex flex-wrap gap-x-4 gap-y-1">
      <a href="{resolve('/billing')}?user={filter}" class="text-[13px] text-[var(--accent-primary)] hover:underline">Every webhook event</a>
      <a href="{resolve('/audit')}?target_user={filter}" class="text-[13px] text-[var(--accent-primary)] hover:underline">The full audit log</a>
    </div>
  </section>
{:else}
  <LoadingCard />
{/if}
