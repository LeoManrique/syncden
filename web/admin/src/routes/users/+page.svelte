<script lang="ts">
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { page } from '$app/state'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import { pluralize } from '@syncden/ui/utils/format'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import UserFilters from '#lib/components/users/UserFilters.svelte'
  import UserRow from '#lib/components/users/UserRow.svelte'
  import { api } from '#lib/api.ts'
  import { sessionEnded } from '#lib/session.svelte.ts'
  import { isUserFiltered, userFiltersFrom, userQueryFor, userSearchFor, type UserFilterValues } from '#lib/users.ts'

  // Every account, a page at a time with how many match in all: searched by
  // email or name, filtered by plan, subscription, override, when the
  // account joined and when it was last active, and sorted. The filters and
  // the page live in the address, so a filtered list can be reloaded, shared
  // with another operator or linked from the Overview.

  let filters = $derived(userFiltersFrom(page.url.searchParams))

  const users = new Loader(() => api.users(userQueryFor(filters)), sessionEnded)
  const plans = new Loader(api.plans, sessionEnded)

  let planRefs = $derived(plans.data?.plans.map((p) => ({ id: p.id, name: p.name })) ?? [])

  $effect(() => {
    void userQueryFor(filters)
    void users.load()
  })

  onMount(() => {
    void plans.load()
  })

  function show(values: UserFilterValues) {
    void goto(`${page.url.pathname}${userSearchFor(values)}`, { reset: false })
  }
</script>

<PageColumn>
  <PageHeader title="Users" description="Every account, with its plan, subscription and usage." />

  <UserFilters values={filters} plans={planRefs} onApply={show} />

  {#if users.failure}
    <LoadFailed failure={users.failure} what="The users" onRetry={() => void users.load()} />
  {:else if users.data}
    {@const data = users.data}
    {@const first = (data.page - 1) * data.page_size + 1}
    {@const last = (data.page - 1) * data.page_size + data.users.length}
    <section class="card overflow-hidden" aria-label="Users">
      {#if data.users.length === 0}
        {#if data.total > 0}
          <EmptyState icon="search" title="No users on this page" description="The list is shorter than this page." />
        {:else if isUserFiltered(filters)}
          <EmptyState icon="search" title="No matching users" description="No account matches these filters." />
        {:else}
          <EmptyState icon="account" title="No users yet" description="Accounts show up here once people sign in." />
        {/if}
      {:else}
        <ol class="divide-y divide-[var(--surface-border)]">
          {#each data.users as user (user.id)}
            <UserRow {user} />
          {/each}
        </ol>
      {/if}
    </section>
    <nav class="flex flex-wrap items-center justify-between gap-3" aria-label="Pages">
      <p class="text-[12px] tabular-nums text-[var(--text-muted)]" role="status">
        {data.users.length > 0 ? `${first}–${last} of ${pluralize(data.total, 'user')}` : pluralize(data.total, 'user')}
      </p>
      {#if data.total > data.page_size || data.page > 1}
        <div class="flex gap-2">
          <button type="button" class="btn btn-secondary" disabled={data.page <= 1} onclick={() => show({ ...filters, page: data.page - 1 })}>
            Previous
          </button>
          <button type="button" class="btn btn-secondary" disabled={last >= data.total} onclick={() => show({ ...filters, page: data.page + 1 })}>
            Next
          </button>
        </div>
      {/if}
    </nav>
  {:else}
    <LoadingCard />
  {/if}
</PageColumn>
