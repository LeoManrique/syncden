<script lang="ts">
  import { sizeUnits, type SizeInput } from '../../plans.ts'

  // A size as the operator enters it: an amount and its unit, side by side.
  // `id` goes to the amount, which the field's label names.
  interface Props {
    id: string
    /** What the size is, for the unit's own label. */
    label: string
    value: SizeInput
    disabled?: boolean
    /** The ids of the field's hint and error. */
    describedBy?: string
    /** Whether the field's value is refused. */
    invalid?: true
  }

  let { id, label, value = $bindable(), disabled = false, describedBy, invalid }: Props = $props()
</script>

<div class="flex gap-2 min-w-0">
  <input
    {id}
    class="input flex-1 min-w-0 tabular-nums"
    type="text"
    inputmode="decimal"
    autocomplete="off"
    aria-invalid={invalid}
    aria-describedby={describedBy}
    {disabled}
    bind:value={value.amount}
  />
  <select class="input w-[72px] shrink-0" aria-label="{label} unit" {disabled} bind:value={value.unit}>
    {#each sizeUnits as unit (unit)}
      <option value={unit}>{unit}</option>
    {/each}
  </select>
</div>
