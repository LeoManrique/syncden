<script lang="ts">
  import { eventOutcomes, eventTypeLabel, type EventFilterValues } from '../../billing.ts'

  // The webhook events' filters: what the relay did with them and their
  // type, among the types it has received. Each applies as it is picked,
  // since neither is typed. The account filter comes from a user page's
  // link and shows apart.
  interface Props {
    values: EventFilterValues
    /** The event types received. */
    types: string[]
    onApply: (values: EventFilterValues) => void
  }

  let { values, types, onApply }: Props = $props()

  let typeOptions = $derived(values.type && !types.includes(values.type) ? [...types, values.type] : types)
</script>

<div class="card p-4 grid gap-3 grid-cols-2 items-end">
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Outcome</span>
    <select class="input" value={values.outcome} onchange={(e) => onApply({ ...values, outcome: e.currentTarget.value as EventFilterValues['outcome'] })}>
      <option value="">Any outcome</option>
      {#each eventOutcomes as outcome (outcome.value)}
        <option value={outcome.value}>{outcome.label}</option>
      {/each}
    </select>
  </label>
  <label class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">Type</span>
    <select class="input" value={values.type} onchange={(e) => onApply({ ...values, type: e.currentTarget.value })}>
      <option value="">Any type</option>
      {#each typeOptions as type (type)}
        <option value={type}>{eventTypeLabel(type)}</option>
      {/each}
    </select>
  </label>
</div>
