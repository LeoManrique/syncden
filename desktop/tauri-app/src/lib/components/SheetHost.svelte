<script lang="ts">
  import AddFolderSheet from './AddFolderSheet.svelte'
  import { navStore } from '../stores/nav.svelte'

  // Shows the navigator's sheet over the shell. Each presentation is a fresh
  // component, so a sheet opened again starts over, keeping nothing typed in it.
</script>

{#if navStore.sheet}
  {@const presented = navStore.sheet}
  {#key presented.id}
    {#if presented.sheet.kind === 'addFolder'}
      <AddFolderSheet presentation={presented.id} joining={presented.sheet.joining} />
    {/if}
  {/key}
{/if}
