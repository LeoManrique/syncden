<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import type { IconName } from '@syncden/ui/components/icons'

  // The inspected item: its icon in a tile, its name, and where it sits.
  interface Props {
    icon: IconName
    name: string
    location: string
  }

  let { icon, name, location }: Props = $props()
</script>

<div class="flex items-start gap-3">
  <span class="w-9 h-9 shrink-0 rounded-[8px] bg-[var(--surface-hover)] flex items-center justify-center text-[var(--text-secondary)]">
    <Icon name={icon} class="w-4 h-4" />
  </span>
  <div class="min-w-0 flex flex-col gap-[3px]">
    <p class="text-[13px] font-semibold text-[var(--text-primary)] break-all line-clamp-2 select-text" title={name}>{name}</p>
    <p class="text-[11px] text-[var(--text-muted)] break-all line-clamp-2">{location}</p>
  </div>
</div>
