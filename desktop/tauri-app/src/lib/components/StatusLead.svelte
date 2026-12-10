<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import type { StatusStyle } from '../config/statusConfig'

  // A row's lead: its status glyph on a square tinted in the status colour.
  let { style }: { style: StatusStyle } = $props()
</script>

<span
  class="w-[26px] h-[26px] shrink-0 rounded-[var(--radius-sm)] flex items-center justify-center"
  style:background-color={style.bgColor}
  style:color={style.color}
>
  <Icon name={style.icon} class="w-[13px] h-[13px]" />
</span>
