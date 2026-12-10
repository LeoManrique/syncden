<script lang="ts">
  // A capsule filter, with its count when it has one, in the accent when
  // picked.
  interface Props {
    label: string
    count?: number
    selected: boolean
    onclick: () => void
  }

  let { label, count, selected, onclick }: Props = $props()
</script>

<button
  type="button"
  aria-pressed={selected}
  {onclick}
  class="inline-flex items-center gap-[5px] px-2.5 py-1 rounded-full text-xs font-medium whitespace-nowrap {selected
    ? 'bg-[var(--accent-subtle)] text-[var(--accent-primary)]'
    : 'bg-[var(--surface-border)] text-[var(--text-secondary)]'}"
>
  {label}
  {#if count !== undefined}
    <span class="tabular-nums {selected ? 'opacity-80' : 'text-[var(--text-muted)]'}">{count}</span>
  {/if}
</button>
