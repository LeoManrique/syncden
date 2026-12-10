<script lang="ts">
  import Icon from './Icon.svelte'
  import { toneColor, type StatusTone } from './tone'

  // The small mark beside a status in a few words: a dot in the tone's
  // colour, a spinner while busy. The sidebar's status line and the
  // connection pill use it.
  let { tone, class: className = '' }: { tone: StatusTone; class?: string } = $props()
</script>

{#if tone === 'busy'}
  <span class="shrink-0 flex {className}" style:color={toneColor[tone]}>
    <Icon name="sync" class="w-[9px] h-[9px] animate-spin" />
  </span>
{:else}
  <span class="w-1.5 h-1.5 rounded-full shrink-0 {className}" style:background={toneColor[tone]}></span>
{/if}
