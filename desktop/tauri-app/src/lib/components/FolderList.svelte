<script lang="ts">
  import { onMount } from 'svelte'
  import FolderRow from './FolderRow.svelte'
  import FolderTile from './FolderTile.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import MiddleText from '@syncden/ui/components/MiddleText.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { configStore, mutationTarget } from '../stores/config.svelte'
  import { devicesStore } from '../stores/devices.svelte'
  import { issueFolderIds, issueStore } from '../stores/issues.svelte'
  import { navStore } from '../stores/nav.svelte'
  import { watchStatusStore } from '../stores/watchStatus.svelte'
  import { fillCopy, joinNames } from '@syncden/ui/utils/format'

  // Home's folder list: the header with Pause all and Add folder, one row per
  // folder in config order, then a row with "Add here" for each folder only
  // other devices sync. No control shows while the configuration is damaged.

  // The poll that keeps "Also on …" and "Add here" current runs while the
  // list shows.
  onMount(() => {
    devicesStore.watch()
    return () => devicesStore.unwatch()
  })

  let damaged = $derived(configStore.config?.damage != null)
  let folders = $derived(configStore.folders)
  let ids = $derived(folders.map((folder) => folder.id))
  let remote = $derived(devicesStore.remoteOnlyFolders(new Set(ids)))
  let paused = $derived(ids.filter((id) => watchStatusStore.statuses[id]?.status === 'paused'))
  let allPaused = $derived(ids.length > 0 && paused.length === ids.length)
  let busy = $derived(ids.some((id) => configStore.isBusy(mutationTarget.folder(id))))

  // The folders the focused issue touches; a folder fades while the card
  // shows an issue about other folders.
  let issueIds = $derived(issueStore.focusedIssue ? issueFolderIds(issueStore.focusedIssue) : null)

  // Pauses every running folder, or resumes them all once every one is
  // paused. Each folder's request fails on its own, under its row.
  function togglePauseAll() {
    if (allPaused) void configStore.setPaused(paused, false)
    else void configStore.setPaused(ids.filter((id) => !paused.includes(id)), true)
  }

  function addFolder(joining: string | null) {
    navStore.present({ kind: 'addFolder', joining })
  }
</script>

<section class="card overflow-hidden">
  <header class="pl-4 pr-3 py-2.5 flex items-center gap-2 border-b border-[var(--surface-border)]">
    <Icon name="folder" class="w-[13px] h-[13px] text-[var(--text-muted)]" />
    <h2 class="flex-1 text-[13px] font-semibold text-[var(--text-primary)]">{ContractCopy.foldersTitle}</h2>
    {#if !damaged}
      {#if folders.length > 0}
        <button type="button" onclick={togglePauseAll} disabled={busy} class="btn btn-ghost">
          <Icon name={allPaused ? 'play' : 'pause'} class="w-[11px] h-[11px]" />
          <span>{allPaused ? ContractCopy.foldersResumeAll : ContractCopy.foldersPauseAll}</span>
        </button>
      {/if}
      <button type="button" onclick={() => addFolder(null)} class="btn {folders.length === 0 ? 'btn-primary' : 'btn-secondary'}">
        <Icon name="plus" class="w-[11px] h-[11px]" />
        <span>{ContractCopy.foldersAddFolder}</span>
      </button>
    {/if}
  </header>

  {#if damaged}
    <p class="p-4 text-xs text-[var(--text-muted)]">{ContractCopy.foldersHidden}</p>
  {:else}
    <div class="divide-y divide-[var(--surface-border)]">
      {#if folders.length === 0}
        <p class="p-4 text-xs text-[var(--text-muted)]">{ContractCopy.foldersEmpty}</p>
      {:else}
        {#each folders as folder (folder.id)}
          <FolderRow {folder} faded={issueIds !== null && !issueIds.includes(folder.id)} />
        {/each}
      {/if}
      <!-- A folder another device syncs and this one does not: the dashed
           tile, its id, where it is, and "Add here", which opens Add folder
           joining it. -->
      {#each remote as folder (folder.id)}
        <div class="px-4 py-3 flex items-center gap-3">
          <FolderTile dashed />
          <div class="flex-1 min-w-0 flex flex-col gap-[3px]">
            <MiddleText text={folder.id} tail={8} class="text-sm font-medium text-[var(--text-secondary)]" />
            <MiddleText
              text={fillCopy(ContractCopy.foldersOnlyOn, {
                names: joinNames(folder.devices.map((device) => devicesStore.name(device))),
              })}
              class="text-[11px] text-[var(--text-muted)]"
            />
          </div>
          <button type="button" onclick={() => addFolder(folder.id)} class="btn btn-secondary shrink-0">
            {ContractCopy.foldersAddHere}
          </button>
        </div>
      {/each}
    </div>
  {/if}
</section>
