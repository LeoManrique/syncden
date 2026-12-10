<script lang="ts">
  import Icon from './Icon.svelte'
  import type { IconName } from './icons'

  // A screen or section header: a 15 px title with an optional small glyph
  // before it, an optional subtitle, and the screen's controls right-aligned
  // in `children`.
  interface Props {
    icon?: IconName
    title: string
    subtitle?: string
    // No space under it: the header of a card's padded title bar, which
    // spaces it itself.
    flush?: boolean
    children?: import('svelte').Snippet
  }

  let { icon, title, subtitle, flush = false, children }: Props = $props()
</script>

<!-- `mb-4` outranks a parent's `:where()`-wrapped `space-y-*`, so the gap
     under a header is 16 px on every screen. -->
<div class="flex items-center justify-between shrink-0 gap-3" class:mb-4={!flush}>
  <div class="min-w-0">
    <h2 class="flex items-center gap-1.5 text-[15px] font-semibold text-[var(--text-primary)]">
      {#if icon}
        <span class="opacity-50 shrink-0"><Icon name={icon} class="w-3.5 h-3.5" /></span>
      {/if}
      <span class="truncate">{title}</span>
    </h2>
    {#if subtitle}
      <p class="text-xs text-[var(--text-muted)] mt-0.5">{subtitle}</p>
    {/if}
  </div>
  {#if children}
    <div class="shrink-0">{@render children()}</div>
  {/if}
</div>
