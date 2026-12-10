<script lang="ts">
  import { tick } from 'svelte'
  import type { PlanRef } from '../../api.ts'
  import {
    activeFilters,
    daysLabel,
    isUserFiltered,
    joinedFilters,
    noUserFilters,
    overrideFilters,
    statusFilters,
    statusLabel,
    type UserFilterValues,
  } from '../../users.ts'

  // The user list's search, filters and order. They apply together, on
  // Apply, and start the list at its first page. A status or span from the
  // address that the form doesn't offer shows as its own choice.
  interface Props {
    values: UserFilterValues
    /** The plans to filter by; none while they load. */
    plans: PlanRef[]
    onApply: (values: UserFilterValues) => void
  }

  let { values, plans, onApply }: Props = $props()

  // The form edits its own copy; the page's filter changes only on Apply.
  let draft = $state<UserFilterValues>({ ...noUserFilters })
  $effect.pre(() => {
    draft = { ...values }
  })

  let filtered = $derived(isUserFiltered(values))
  let search = $state<HTMLInputElement>()

  // Clear goes away with the filters, so focus moves to the search.
  async function clear() {
    onApply({ ...noUserFilters, sort: values.sort })
    await tick()
    search?.focus()
  }

  function apply(event: SubmitEvent) {
    event.preventDefault()
    onApply({ ...draft, q: draft.q.trim(), page: 1 })
  }
</script>

{#snippet daysFilter(label: string, offered: number[], key: 'joined' | 'active')}
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">{label}</span>
    <select class="input" bind:value={draft[key]}>
      <option value={0}>Any time</option>
      {#each offered as days (days)}
        <option value={days}>{daysLabel(days)}</option>
      {/each}
      {#if draft[key] > 0 && !offered.includes(draft[key])}
        <option value={draft[key]}>{daysLabel(draft[key])}</option>
      {/if}
    </select>
  </label>
{/snippet}

<form class="card p-4 grid gap-3 grid-cols-2 md:grid-cols-3 items-end" onsubmit={apply}>
  <label class="col-span-2 md:col-span-3 flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Search</span>
    <input class="input" type="search" placeholder="Email or name" autocomplete="off" bind:this={search} bind:value={draft.q} />
  </label>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Plan</span>
    <select class="input" bind:value={draft.plan}>
      <option value="">All plans</option>
      {#each plans as plan (plan.id)}
        <option value={plan.id}>{plan.name}</option>
      {/each}
      {#if draft.plan && !plans.some((p) => p.id === draft.plan)}
        <option value={draft.plan}>{draft.plan}</option>
      {/if}
    </select>
  </label>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Subscription</span>
    <select class="input" bind:value={draft.status}>
      <option value="">Any status</option>
      {#each statusFilters as status (status.value)}
        <option value={status.value}>{status.label}</option>
      {/each}
      {#if draft.status && !statusFilters.some((s) => s.value === draft.status)}
        <option value={draft.status}>{statusLabel(draft.status)}</option>
      {/if}
    </select>
  </label>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Override</span>
    <select class="input" bind:value={draft.override}>
      <option value="">Any</option>
      {#each overrideFilters as override (override.value)}
        <option value={override.value}>{override.label}</option>
      {/each}
    </select>
  </label>
  {@render daysFilter('Joined', joinedFilters, 'joined')}
  {@render daysFilter('Last active', activeFilters, 'active')}
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Order</span>
    <select class="input" bind:value={draft.sort}>
      <option value="">Newest first</option>
      <option value="active">Recently active first</option>
      <option value="storage">Largest first</option>
    </select>
  </label>
  <div class="col-span-2 md:col-span-3 flex justify-end gap-2">
    {#if filtered}
      <button type="button" class="btn btn-secondary" onclick={() => void clear()}>Clear</button>
    {/if}
    <button type="submit" class="btn btn-primary">Apply</button>
  </div>
</form>
