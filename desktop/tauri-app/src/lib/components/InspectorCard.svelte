<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { navStore } from '../stores/nav.svelte'

  // The inspector's frame: "Details" and the close button over its content,
  // which scrolls inside the card, with no bar. Escape closes it too.
  interface Props {
    onClose: () => void
    children: import('svelte').Snippet
  }

  let { onClose, children }: Props = $props()

  // Escape closes it, unless a sheet is up to take the key or the key ends
  // an input method's composition.
  function onWindowKey(e: KeyboardEvent) {
    if (e.key === 'Escape' && !e.isComposing && navStore.sheet === null && !e.defaultPrevented) onClose()
  }
</script>

<svelte:window onkeydown={onWindowKey} />

<div class="h-full overflow-y-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
  <section class="card p-4 flex flex-col gap-3">
    <div class="flex items-center">
      <h3 class="flex-1 text-[15px] font-semibold text-[var(--text-primary)]">{ContractCopy.filesDetails}</h3>
      <button
        type="button"
        onclick={onClose}
        class="w-[22px] h-[22px] flex items-center justify-center rounded-[var(--radius-sm)] text-[var(--text-muted)] hover:bg-[var(--surface-hover)]"
        title={ContractCopy.filesClose}
        aria-label={ContractCopy.filesClose}
      >
        <Icon name="x" class="w-[11px] h-[11px]" />
      </button>
    </div>
    {@render children()}
  </section>
</div>
