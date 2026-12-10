<script lang="ts">
  // A thin usage bar: `percent` (0 to 100, clamped) of the track filled, in
  // the warning colour when `warning`.
  interface Props {
    percent: number
    warning?: boolean
  }
  let { percent, warning = false }: Props = $props()
</script>

<div class="h-1.5 rounded-full bg-[var(--surface-hover)] overflow-hidden">
  <div
    class="h-full rounded-full transition-all {warning ? 'bg-[var(--status-warning)]' : 'bg-[var(--accent-primary)]'}"
    style:width="{Math.max(0, Math.min(100, percent))}%"
  ></div>
</div>
