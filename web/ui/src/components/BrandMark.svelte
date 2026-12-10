<script lang="ts">
  import Icon from './Icon.svelte'

  // The accent square with the sync glyph: the sidebar's brand and the top of
  // the sign-in card.
  let { size = 32 }: { size?: number } = $props()
</script>

<span
  class="shrink-0 flex items-center justify-center bg-[var(--accent-primary)] text-[var(--bg-primary)]"
  style:width="{size}px"
  style:height="{size}px"
  style:border-radius="{size / 4}px"
>
  <Icon name="sync" class="" size={size / 2} />
</span>
