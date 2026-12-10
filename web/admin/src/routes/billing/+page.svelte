<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { goto } from '$app/navigation'
  import { page } from '$app/state'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import AccountFilterChip from '#lib/components/AccountFilterChip.svelte'
  import LoadMore from '#lib/components/LoadMore.svelte'
  import EventFilters from '#lib/components/billing/EventFilters.svelte'
  import EventRow from '#lib/components/billing/EventRow.svelte'
  import ReconcileCard from '#lib/components/billing/ReconcileCard.svelte'
  import StripeCard from '#lib/components/billing/StripeCard.svelte'
  import { api, type EventsQuery, type WebhookEvent } from '#lib/api.ts'
  import { eventFiltersFrom, eventQueryFor, eventSearchFor, isEventFiltered, type EventFilterValues } from '#lib/billing.ts'
  import { PagedList } from '#lib/paged-list.svelte.ts'
  import { sessionEnded } from '#lib/session.svelte.ts'

  // Stripe as the relay uses it, the daily reconcile, and every webhook
  // event, the most recently received first, filtered by the address. While
  // a sync or a reconcile is under way the page polls the status.

  const POLL_MS = 2000

  let filters = $derived(eventFiltersFrom(page.url.searchParams))

  const status = new Loader(api.billingStatus, sessionEnded)

  const events = new PagedList<EventsQuery, WebhookEvent>(async (query, before) => {
    const answer = await api.events({ ...query, before })
    return { items: answer.events, next: answer.next_before || null }
  })

  onMount(() => {
    void status.load()
  })

  let busy = $derived(Boolean(status.data && (status.data.syncing || status.data.reconcile.running)))

  $effect(() => {
    if (!busy) return
    let stopped = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const next = () => {
      timer = setTimeout(async () => {
        await status.refresh()
        if (!stopped) next()
      }, POLL_MS)
    }
    next()
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  })

  // The Overview links to the Reconcile card, which renders only once the
  // status loads, after the browser looked for it.
  let scrolled = false
  $effect(() => {
    if (scrolled || !status.data || page.url.hash !== '#reconcile') return
    scrolled = true
    void tick().then(() => document.getElementById('reconcile')?.scrollIntoView())
  })

  $effect(() => {
    void events.load(eventQueryFor(filters))
  })

  function apply(values: EventFilterValues) {
    void goto(`${page.url.pathname}${eventSearchFor(values)}`, { reset: false })
  }
</script>

<PageColumn>
  <PageHeader title="Billing" description="Stripe, the daily reconcile, and every webhook event with what Syncden did with it." />

  {#if status.failure}
    <LoadFailed failure={status.failure} what="Billing" onRetry={() => void status.load()} />
  {:else if status.data}
    <div class="grid gap-4 md:grid-cols-2 items-start">
      <StripeCard status={status.data} onSynced={() => void status.refresh()} />
      <ReconcileCard status={status.data} onRefresh={() => status.refresh()} />
    </div>
  {:else}
    <LoadingCard />
  {/if}

  <h2 class="text-[15px] font-semibold text-[var(--text-primary)]">Webhook events</h2>

  <EventFilters values={filters} types={status.data?.event_types ?? []} onApply={apply} />

  {#if filters.user}
    <AccountFilterChip userId={filters.user} onRemove={() => apply({ ...filters, user: '' })} />
  {/if}

  {#if events.failure}
    <LoadFailed failure={events.failure} what="The webhook events" onRetry={() => void events.load(eventQueryFor(filters))} />
  {:else if events.items}
    <section class="card overflow-hidden" aria-label="Webhook events">
      {#if events.items.length === 0}
        {#if isEventFiltered(filters)}
          <EmptyState icon="search" title="No matching events" description="No webhook event matches these filters." />
        {:else}
          <EmptyState icon="card" title="No events yet" description="Events Stripe sends to the webhook show up here, kept for a year." />
        {/if}
      {:else}
        <ol class="divide-y divide-[var(--surface-border)]">
          {#each events.items as event (event.id)}
            <EventRow {event} />
          {/each}
        </ol>
      {/if}
    </section>
    <LoadMore list={events} what="events" />
  {:else}
    <LoadingCard />
  {/if}
</PageColumn>
