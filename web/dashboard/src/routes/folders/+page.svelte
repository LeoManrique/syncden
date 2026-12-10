<script lang="ts">
  import { onMount } from 'svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import { formatSize, pluralize } from '@syncden/ui/utils/format'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import FolderCard from '#lib/components/folders/FolderCard.svelte'
  import { api } from '#lib/api.ts'
  import { syncedBy } from '#lib/folders.ts'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'

  // Every folder of the account, one card each: what it stores, its files,
  // its last change and the devices that sync it. A folder no device syncs
  // stays until Syncden deletes its copy, 7 days on, and says when.

  const folders = new Loader(api.folders)

  onMount(() => {
    void folders.load()
  })
</script>

<PageColumn>
  <PageHeader title="Folders" description="The folders your devices sync, and what each one stores." />

  {#if folders.failure}
    <LoadFailed failure={folders.failure} what="Your folders" onRetry={() => void folders.load()} />
  {:else if folders.data}
    {@const data = folders.data}
    {#if data.folders.length > 0}
      <p class="text-[13px] text-[var(--text-secondary)]">
        {pluralize(data.folders.length, 'folder')} · <span class="tabular-nums">{formatSize(data.used_bytes)}</span> stored
      </p>
      {#each data.folders as folder (folder.folder_id)}
        <FolderCard {folder} usedBytes={data.used_bytes} devices={syncedBy(folder.folder_id, data.devices)} />
      {/each}
    {:else}
      <div class="card">
        <EmptyState icon="folder" title="No folders yet" description="Add a folder in the Syncden app on your computer or phone." />
      </div>
    {/if}
  {:else}
    <div class="card p-4 flex flex-col gap-3" role="status" aria-label="Loading">
      <Skeleton class="h-4 w-1/3" />
      <Skeleton class="h-2.5 w-full" />
      <Skeleton class="h-3 w-1/2" />
    </div>
  {/if}
</PageColumn>
