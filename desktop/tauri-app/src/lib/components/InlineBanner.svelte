<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import type { IconName } from '@syncden/ui/components/icons'
  import type { Snippet } from 'svelte'

  // An inline notice in its status colours: a glyph, the message, an optional
  // action beside it, optional content under it, and an optional close button.
  interface Props {
    kind: 'info' | 'warning' | 'error'
    icon: IconName
    message: string
    trailing?: Snippet
    below?: Snippet
    onDismiss?: () => void
  }

  let { kind, icon, message, trailing, below, onDismiss }: Props = $props()
</script>

<div
  class="flex {below ? 'items-start' : 'items-center'} gap-3 px-4 py-3 rounded-[var(--radius-xl)] border text-[13px]"
  style:color="var(--status-{kind})"
  style:background-color="var(--status-{kind}-bg)"
  style:border-color="color-mix(in srgb, var(--status-{kind}) {kind === 'info' ? 20 : 30}%, transparent)"
  role={kind === 'error' ? 'alert' : 'status'}
>
  <Icon name={icon} class="w-4 h-4 shrink-0" />
  <div class="min-w-0 flex flex-col items-start gap-2">
    <p class="font-medium text-[var(--text-primary)] leading-snug">{message}</p>
    {#if below}{@render below()}{/if}
  </div>
  {#if trailing}
    <div class="shrink-0">{@render trailing()}</div>
  {/if}
  <span class="flex-1"></span>
  {#if onDismiss}
    <button type="button" onclick={onDismiss} title={ContractCopy.homeDismiss} class="shrink-0 text-[var(--text-faint)] hover:text-[var(--text-muted)]">
      <Icon name="x" class="w-3.5 h-3.5" />
    </button>
  {/if}
</div>
