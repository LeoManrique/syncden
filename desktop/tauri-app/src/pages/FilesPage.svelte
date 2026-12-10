<script lang="ts">
  import { onMount } from 'svelte'
  import FileBrowser from './files/FileBrowser.svelte'
  import SectionHeader from '@syncden/ui/components/SectionHeader.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { devicesStore } from '../lib/stores/devices.svelte'
  import { ALL_FILES } from '../lib/utils/fileIndex'

  // The Files page: every synced file, one group per folder in the config's
  // order, with search, filters and the picked file's details. The browser
  // fills the page's height.

  // The delete's question counts the folder's devices.
  onMount(() => {
    devicesStore.watch()
    return () => devicesStore.unwatch()
  })
</script>

<SectionHeader icon="file" title={ContractCopy.shellPageFiles} subtitle={ContractCopy.filesSubtitleAll} />

<div class="flex-1 min-h-0 flex flex-col">
  <FileBrowser scope={ALL_FILES} />
</div>
