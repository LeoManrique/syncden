<script lang="ts">
  import { tick } from 'svelte'
  import { auditActions, isFiltered, noAuditFilters, type AuditFilterValues } from '../../audit.ts'

  // The Audit log's filters: what happened, who did it, and between which
  // days. They apply together, on Apply, so typing an address never asks
  // the relay for each letter.
  interface Props {
    values: AuditFilterValues
    onApply: (values: AuditFilterValues) => void
  }

  let { values, onApply }: Props = $props()

  // The form edits its own copy; the page's filter changes only on Apply.
  let draft = $state<AuditFilterValues>({ ...noAuditFilters })
  $effect.pre(() => {
    draft = { ...values }
  })

  let filtered = $derived(isFiltered(values))

  let firstField = $state<HTMLSelectElement>()

  // Clear goes away with the filters, so focus moves to the first field.
  async function clear() {
    onApply({ ...noAuditFilters })
    await tick()
    firstField?.focus()
  }

  function apply(event: SubmitEvent) {
    event.preventDefault()
    onApply({ ...draft, actor: draft.actor.trim() })
  }
</script>

<form class="card p-4 grid gap-3 grid-cols-2 md:grid-cols-4 items-end" onsubmit={apply}>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Action</span>
    <select class="input" bind:this={firstField} bind:value={draft.action}>
      <option value="">All actions</option>
      {#each Object.entries(auditActions) as [action, label] (action)}
        <option value={action}>{label}</option>
      {/each}
    </select>
  </label>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Account</span>
    <input class="input" type="email" placeholder="name@example.com" autocomplete="off" bind:value={draft.actor} />
  </label>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">From</span>
    <input class="input" type="date" max={draft.to || undefined} bind:value={draft.from} />
  </label>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">To</span>
    <input class="input" type="date" min={draft.from || undefined} bind:value={draft.to} />
  </label>
  <div class="col-span-2 md:col-span-4 flex justify-end gap-2">
    {#if filtered}
      <button type="button" class="btn btn-secondary" onclick={() => void clear()}>Clear</button>
    {/if}
    <button type="submit" class="btn btn-primary">Apply</button>
  </div>
</form>
