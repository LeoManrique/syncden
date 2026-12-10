<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'

  // A folder row's left anchor: a neutral folder glyph on a quiet tile, dashed
  // for a folder this device does not have.
  let { dashed = false }: { dashed?: boolean } = $props()
</script>

<span
  class="w-[34px] h-[34px] shrink-0 flex items-center justify-center rounded-[8px] text-[var(--text-muted)] {dashed
    ? 'border border-dashed border-[var(--surface-border-strong)]'
    : 'bg-[var(--surface-hover)]'}"
>
  <Icon name="folder" class="w-3.5 h-3.5" />
</span>
