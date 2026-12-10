<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { FolderMode } from '@syncden/ui/contract/types'

  // The "?" beside the rules: a popup explaining the lists on screen, with an
  // example for the current mode. A click outside it or Escape closes it.
  interface Props {
    mode: FolderMode
  }

  let { mode }: Props = $props()

  let open = $state(false)
  let root: HTMLDivElement | undefined = $state()

  function closeOutside(event: PointerEvent) {
    if (open && root && !root.contains(event.target as Node)) open = false
  }

  // Caught on the window before anything else sees it, wherever focus is:
  // Escape closes the popup alone, not the sheet around it.
  function closeOnEscape(event: KeyboardEvent) {
    if (!open || event.key !== 'Escape') return
    event.preventDefault()
    event.stopPropagation()
    open = false
  }
</script>

<svelte:window onpointerdown={closeOutside} onkeydowncapture={closeOnEscape} />

<div bind:this={root} class="relative shrink-0 self-start">
  <button
    type="button"
    onclick={() => (open = !open)}
    class="w-6 h-6 flex items-center justify-center rounded-full text-[var(--text-muted)] hover:text-[var(--text-primary)] transition-colors"
    title={ContractCopy.foldersHelp}
    aria-label={ContractCopy.foldersHelp}
    aria-expanded={open}
  >
    <Icon name="help" class="w-4 h-4" />
  </button>
  {#if open}
    <div
      role="note"
      class="absolute bottom-full left-0 mb-1 z-10 w-[280px] flex flex-col gap-2 p-3 rounded-lg border border-[var(--surface-border-strong)] bg-[var(--bg-elevated)] shadow-[var(--shadow-lg)] text-[13px]"
    >
      <p class="text-[var(--text-primary)]">
        {mode === FolderMode.Only ? ContractCopy.foldersHelpOnly : ContractCopy.foldersHelpExcept}
      </p>
      <!-- The example as the areas would hold it: in Include each list under
           its label, otherwise the one list. -->
      <div
        class="flex flex-col gap-1.5 p-2 rounded-[var(--radius-sm)] border border-[var(--surface-border-strong)] bg-[var(--bg-primary)]"
      >
        {#if mode === FolderMode.Only}
          {@render exampleList(ContractCopy.foldersHelpOnlyExampleInclude, ContractCopy.foldersIncludeLabel)}
          {@render exampleList(ContractCopy.foldersHelpOnlyExampleExcept, ContractCopy.foldersExceptLabel)}
        {:else}
          {@render exampleList(ContractCopy.foldersHelpExceptExample)}
        {/if}
      </div>
      <p class="text-[var(--text-primary)]">
        {mode === FolderMode.Only ? ContractCopy.foldersHelpOnlyMeaning : ContractCopy.foldersHelpExceptMeaning}
      </p>
      <p class="text-[var(--text-muted)]">{ContractCopy.foldersHelpShared}</p>
    </div>
  {/if}
</div>

{#snippet exampleList(lines: string, label?: string)}
  <div class="flex flex-col gap-0.5">
    {#if label}
      <span class="text-xs font-medium text-[var(--text-secondary)]">{label}</span>
    {/if}
    <pre class="font-mono text-[var(--text-primary)]">{lines}</pre>
  </div>
{/snippet}
