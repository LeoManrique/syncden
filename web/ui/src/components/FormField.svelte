<script lang="ts">
  import type { Snippet } from 'svelte'

  // A labelled field: the label over the control, an optional hint under it.
  interface Props {
    label: string
    hint?: string
    children: Snippet
  }

  let { label, hint, children }: Props = $props()
</script>

<div class="flex flex-col gap-[5px] min-w-0">
  <span class="text-xs font-medium text-[var(--text-secondary)]">{label}</span>
  {@render children()}
  {#if hint}
    <p class="text-[11px] text-[var(--text-muted)]">{hint}</p>
  {/if}
</div>
