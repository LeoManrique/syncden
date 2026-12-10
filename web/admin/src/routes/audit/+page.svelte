<script lang="ts">
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { goto } from '$app/navigation'
  import { page } from '$app/state'
  import AccountFilterChip from '#lib/components/AccountFilterChip.svelte'
  import LoadMore from '#lib/components/LoadMore.svelte'
  import AuditFilters from '#lib/components/audit/AuditFilters.svelte'
  import AuditRow from '#lib/components/audit/AuditRow.svelte'
  import { api, type AuditEntry, type AuditQuery } from '#lib/api.ts'
  import { filtersFrom, isFiltered, queryFor, searchFor, type AuditFilterValues } from '#lib/audit.ts'
  import { PagedList } from '#lib/paged-list.svelte.ts'

  // Every sign-in to the console and every change made in it, newest first:
  // filtered by action, account and days, kept in the address so a filtered
  // log can be reloaded or shared with another operator. A user page's link
  // narrows it to the entries about that account, a filter shown by the
  // account's email that a click removes.

  let filters = $derived(filtersFrom(page.url.searchParams))

  const log = new PagedList<AuditQuery, AuditEntry>(async (query, before) => {
    const answer = await api.audit({ ...query, before })
    return { items: answer.entries, next: answer.next_before || null }
  })

  $effect(() => {
    void log.load(queryFor(filters))
  })

  function apply(values: AuditFilterValues) {
    void goto(`${page.url.pathname}${searchFor(values)}`, { reset: false })
  }
</script>

<PageColumn>
  <PageHeader title="Audit log" description="Every sign-in to the console and every change made in it, kept for a year." />

  <AuditFilters values={filters} onApply={apply} />

  {#if filters.target_user}
    <AccountFilterChip userId={filters.target_user} onRemove={() => apply({ ...filters, target_user: '' })} />
  {/if}

  {#if log.failure}
    <LoadFailed failure={log.failure} what="The audit log" onRetry={() => void log.load(queryFor(filters))} />
  {:else if log.items}
    <section class="card overflow-hidden" aria-label="Entries">
      {#if log.items.length === 0}
        {#if isFiltered(filters)}
          <EmptyState icon="search" title="No matching entries" description="Nothing in the log matches these filters." />
        {:else}
          <EmptyState icon="history" title="Nothing recorded yet" description="Sign-ins and changes made in the console show up here." />
        {/if}
      {:else}
        <ol class="divide-y divide-[var(--surface-border)]">
          {#each log.items as entry (entry.id)}
            <AuditRow {entry} />
          {/each}
        </ol>
      {/if}
    </section>
    <LoadMore list={log} what="entries" />
  {:else}
    <LoadingCard />
  {/if}
</PageColumn>
