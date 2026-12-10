<script lang="ts">
  import { client } from '../api/client'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractPolicy } from '@syncden/ui/contract/policy'
  import { logError } from '../log'
  import { updateStore } from '../stores/update.svelte'

  // How to install the newer version: the install one-liner as a code chip, or
  // the release page where the script does not run.

  // Opening can fail (a malformed URL, no browser), so the error is logged.
  function openRelease(url: string) {
    client.openExternalUrl(url).catch((err) => logError('update.openRelease', err))
  }
</script>

{#if updateStore.info?.available}
  {#if updateStore.offersInstallCommand}
    <!-- The one-liner comes from the generated contract policy; a click
         selects it whole for a manual copy. -->
    <code class="px-2 py-0.5 rounded bg-[var(--bg-primary)] text-xs font-mono text-[var(--text-muted)] cursor-pointer select-all break-all" title={ContractCopy.shellSelectToCopyHelp}>
      {ContractPolicy.installCommand}
    </code>
  {:else}
    <!-- Windows, or a host whose platform is unknown: the release page is
         the affordance that always works. -->
    <button type="button" onclick={() => openRelease(updateStore.info!.url)} class="text-[var(--status-info)] hover:underline">
      {ContractCopy.shellDownloadRelease}
    </button>
  {/if}
{/if}
