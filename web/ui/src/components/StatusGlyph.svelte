<script lang="ts">
  import Icon from './Icon.svelte'
  import type { IconName } from './icons'
  import { toneBackground, toneColor, type StatusTone } from './tone'

  // The large round mark of a status card and the gates: the tone's colour
  // on its tinted disc, a spinner instead of the icon while busy.
  let { icon, tone, size = 48 }: { icon: IconName; tone: StatusTone; size?: number } = $props()
</script>

<span
  class="shrink-0 rounded-full flex items-center justify-center"
  style:width="{size}px"
  style:height="{size}px"
  style:background={toneBackground[tone]}
  style:color={toneColor[tone]}
>
  <Icon name={tone === 'busy' ? 'sync' : icon} class={tone === 'busy' ? 'animate-spin' : ''} size={Math.round(size * 0.42)} />
</span>
