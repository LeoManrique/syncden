<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { navStore } from '../stores/nav.svelte'
  import { updateStore } from '../stores/update.svelte'
  import { fillCopy } from '@syncden/ui/utils/format'

  // A dismissible notice of a newer version at the foot of Home. "How to
  // update" opens Settings, where the install command is.
</script>

{#if updateStore.info && updateStore.showsNotice}
  <div class="pt-1 flex items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
    <Icon name="download" class="w-[11px] h-[11px]" />
    <span>{fillCopy(ContractCopy.homeUpdateAvailable, { version: updateStore.info.version })}</span>
    <button type="button" onclick={() => navStore.go('settings')} class="font-medium text-[var(--accent-primary)] hover:underline">
      {ContractCopy.homeHowToUpdate}
    </button>
    <button
      type="button"
      onclick={() => updateStore.dismiss()}
      title={ContractCopy.homeDismiss}
      aria-label={ContractCopy.homeDismiss}
      class="text-[var(--text-faint)] hover:text-[var(--text-muted)] transition-colors"
    >
      <Icon name="x" class="w-[9px] h-[9px]" />
    </button>
  </div>
{/if}
