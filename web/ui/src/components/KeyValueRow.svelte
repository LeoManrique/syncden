<script lang="ts">
  // A muted label on the left, its value on the right. `selectable` marks an
  // identifier: copyable, with its whole value as a tooltip.
  interface Props {
    label: string
    value: string
    mono?: boolean
    selectable?: boolean
    tooltip?: string
  }

  let { label, value, mono = false, selectable = false, tooltip }: Props = $props()
</script>

<div class="flex items-center gap-2 text-xs min-w-0">
  <span class="text-[var(--text-muted)] shrink-0">{label}</span>
  <span class="flex-1"></span>
  <span
    class="truncate text-[var(--text-secondary)] {mono ? 'font-mono' : ''} {selectable ? 'select-text' : ''}"
    title={tooltip ?? (selectable ? value : undefined)}>{value}</span
  >
</div>
