<script lang="ts">
  import { fade } from 'svelte/transition'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { ContractPolicy } from '@syncden/ui/contract/policy'

  // The spinner while the app starts, with a line naming the running step. It
  // appears only after the contract's grace period, so a fast start never
  // flashes it.
  let { label }: { label: string } = $props()

  let visible = $state(false)
  $effect(() => {
    const timer = setTimeout(() => (visible = true), ContractPolicy.spinnerGraceMs)
    return () => clearTimeout(timer)
  })
</script>

<div class="min-h-screen bg-[var(--bg-primary)] flex items-center justify-center">
  {#if visible}
    <div class="flex flex-col items-center gap-3" in:fade={{ duration: 150 }}>
      <Icon name="sync" class="w-10 h-10 text-[var(--accent-primary)] animate-spin" />
      <p class="text-sm text-[var(--text-muted)]">{label}</p>
    </div>
  {/if}
</div>
