<script lang="ts">
  import { untrack } from 'svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import FileInspector from './FileInspector.svelte'
  import FilterChip from '@syncden/ui/components/FilterChip.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InspectorCard from '../../lib/components/InspectorCard.svelte'
  import InspectorSplit from '../../lib/components/InspectorSplit.svelte'
  import SearchField from '@syncden/ui/components/SearchField.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import StatusPill from '@syncden/ui/components/StatusPill.svelte'
  import TreeToolbar from '../../lib/components/TreeToolbar.svelte'
  import TreeView from '../../lib/components/TreeView.svelte'
  import { TreeState } from '../../lib/components/treeState.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { ContractPolicy } from '@syncden/ui/contract/policy'
  import { fileStatusStyle } from '../../lib/config/statusConfig'
  import { configStore } from '../../lib/stores/config.svelte'
  import { filesStore } from '../../lib/stores/files.svelte'
  import { navStore } from '../../lib/stores/nav.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import {
    directoryKeys,
    fileFilters,
    fileRefKey,
    fileRefOf,
    filterMatches,
    sameFileRef,
    sameScope,
    scopeFolderQuery,
    type FileFilter,
    type FileScope,
  } from '../../lib/utils/fileIndex'
  import { allFolderKeys, treeKey, type TreeNode } from '../../lib/utils/fileTree'
  import { fileCount } from '../../lib/utils/folders'
  import { basename, fillCopy, formatSize, formatTimeAgo } from '@syncden/ui/utils/format'
  import { fileLocation, revealFile } from './files'
  import { FileStatus, type TrackedFile } from '@syncden/ui/contract/types'

  // A file browser: the files of `scope` as a tree, with a search and the
  // Pending and Errors filters (which flatten it into a list), and the picked
  // file's inspector beside it. It is `height` px tall, or fills its flex
  // column without one.
  let { scope, height }: { scope: FileScope; height?: number } = $props()

  // The browser opens the store on its scope and closes it when it goes. The
  // effect follows the scope's value, not the object, so a caller that hands
  // over an equal scope never reopens the store; the store's own state stays
  // out of its dependencies, since `open` reads and writes it.
  let scopeKey = $derived(scopeFolderQuery(scope))
  $effect(() => {
    void scopeKey
    const open = untrack(() => scope)
    untrack(() => void filesStore.open(open))
    return () => untrack(() => filesStore.close(open))
  })

  // Kept while the inspector covers the browser in a narrow window.
  const tree = new TreeState()
  let query = $state('')
  let filter = $state<FileFilter>('all')

  let index = $derived(filesStore.index)
  let needle = $derived(query.trim().toLowerCase())
  let showsTree = $derived(filter === 'all' && needle === '')
  let isAll = $derived(scope.kind === 'all')
  // The Files page shows a group per folder even before any file arrives; a
  // Files tab has no tree until its folder holds something.
  let isEmpty = $derived(isAll ? configStore.folders.length === 0 : filesStore.files.length === 0)

  // The Files page's groups, or, on a Files tab, the folder's children: its
  // own root is the page.
  let roots = $derived.by((): TreeNode<TrackedFile>[] =>
    scope.kind === 'all' ? index.groups(configStore.folders) : (index.trees.get(scope.id)?.children ?? []),
  )
  let folderKeys = $derived(allFolderKeys(roots))

  let matches = $derived(
    index.leaves.filter((file) => filterMatches(filter, file.status) && (needle === '' || file.relative_path.toLowerCase().includes(needle))),
  )

  // The expansion is seeded once the first read lands. On the Files page
  // every group opens, its directories closed but the picked file's; on a
  // Files tab every directory opens for a small folder, only the picked
  // file's for a big one.
  $effect(() => {
    if (!filesStore.loaded || !sameScope(filesStore.scope, scope) || tree.seeded) return
    const picked = navStore.selectedFile === null ? [] : directoryKeys(navStore.selectedFile)
    if (scope.kind === 'all') {
      tree.seed([...configStore.folders.map((folder) => treeKey(folder.id, '')), ...picked])
    } else {
      tree.seed(filesStore.files.length <= ContractPolicy.treeExpandAllLimit ? folderKeys : picked)
    }
  })

  function select(file: TrackedFile) {
    navStore.selectedFile = fileRefOf(file)
  }

  function onRowKey(e: KeyboardEvent, file: TrackedFile) {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault()
      select(file)
    }
  }

  function rowClass(file: TrackedFile): string {
    return sameFileRef(navStore.selectedFile, fileRefOf(file))
      ? 'bg-[var(--accent-subtle)]'
      : 'hover:bg-[var(--surface-hover)] focus-visible:bg-[var(--surface-hover)]'
  }
</script>

<!-- A file's status: a quiet check when synced, its pill otherwise. -->
{#snippet statusMark(file: TrackedFile)}
  {#if file.status === FileStatus.Synced}
    <span class="w-[18px] flex justify-center text-[var(--status-success)]" title={ContractCopy.fileStatusSynced}>
      <Icon name="check" class="w-2.5 h-2.5" />
    </span>
  {:else}
    {@const style = fileStatusStyle(file)}
    <StatusPill label={style.label} color={style.color} bgColor={style.bgColor} />
  {/if}
{/snippet}

<!-- A file in the tree: its name, status, size and when it last changed. -->
{#snippet treeRow(file: TrackedFile, indent: number)}
  {@const changed = formatTimeAgo(file.last_modified, tickStore.now)}
  <div
    role="button"
    tabindex="0"
    class="flex items-center gap-2 py-[5px] pr-3 cursor-default select-none outline-none {rowClass(file)}"
    style:padding-left="{indent + 20}px"
    onclick={() => select(file)}
    ondblclick={() => revealFile(file)}
    onkeydown={(e) => onRowKey(e, file)}
  >
    <Icon name="file" class="w-3 h-3 shrink-0 text-[var(--text-muted)]" />
    <span class="flex-1 min-w-0 truncate text-[13px] text-[var(--text-primary)]">{basename(file.relative_path)}</span>
    {@render statusMark(file)}
    <span class="w-16 shrink-0 text-right text-[11px] tabular-nums text-[var(--text-muted)]">{formatSize(file.file_size)}</span>
    <span class="w-14 shrink-0 text-right text-[11px] tabular-nums text-[var(--text-faint)]" title={changed.tooltip}>{changed.label}</span>
  </div>
{/snippet}

<!-- The end of a folder's group row on the Files page: "No files yet" for a
     folder with none, its Pending and Errors counts when they are not zero,
     and the way to the folder's page. -->
{#snippet groupTrailing(group: TreeNode<TrackedFile>)}
  {@const pending = index.count('pending', group.syncFolder)}
  {@const errors = index.count('errors', group.syncFolder)}
  <div class="flex items-center gap-2">
    {#if group.children.length === 0}
      <span class="text-[11px] text-[var(--text-muted)]">{ContractCopy.foldersNoFiles}</span>
    {/if}
    {#if pending > 0}
      <StatusPill
        label={fillCopy(ContractCopy.filesGroupPending, { count: pending })}
        color="var(--status-warning)"
        bgColor="var(--status-warning-bg)"
      />
    {/if}
    {#if errors > 0}
      <StatusPill
        label={fillCopy(ContractCopy.filesGroupErrors, { count: errors })}
        color="var(--status-error)"
        bgColor="var(--status-error-bg)"
      />
    {/if}
    <button
      type="button"
      class="text-xs font-medium text-[var(--accent-primary)] hover:underline"
      onclick={() => navStore.openFolder(group.syncFolder)}
    >
      {ContractCopy.filesFolderDetails}
    </button>
  </div>
{/snippet}

<!-- A file in a search's or a filter's list: its name over where it sits,
     its status and size. -->
{#snippet listRow(file: TrackedFile)}
  <div
    role="button"
    tabindex="0"
    class="flex items-center gap-2.5 px-4 py-[7px] cursor-default select-none outline-none {rowClass(file)}"
    onclick={() => select(file)}
    ondblclick={() => revealFile(file)}
    onkeydown={(e) => onRowKey(e, file)}
  >
    <Icon name="file" class="w-3 h-3 shrink-0 text-[var(--text-muted)]" />
    <div class="flex-1 min-w-0 flex flex-col gap-0.5">
      <span class="truncate text-[13px] text-[var(--text-primary)]">{basename(file.relative_path)}</span>
      <span class="truncate text-[11px] text-[var(--text-muted)]">{fileLocation(fileRefOf(file), scope)}</span>
    </div>
    {@render statusMark(file)}
    <span class="w-16 shrink-0 text-right text-[11px] tabular-nums text-[var(--text-muted)]">{formatSize(file.file_size)}</span>
  </div>
{/snippet}

{#snippet browser()}
  <section class="card flex-1 min-w-0 flex flex-col overflow-hidden">
    <div class="flex flex-wrap items-center gap-2.5 px-3 py-2.5 border-b border-[var(--surface-border)]">
      <div class="w-full" style:max-width="{ContractLayout.fileSearchWidth}px">
        <SearchField placeholder={isAll ? ContractCopy.filesSearchAll : ContractCopy.filesSearch} bind:value={query} />
      </div>
      <div class="flex gap-1.5">
        {#each fileFilters as option (option.filter)}
          <FilterChip
            label={option.title}
            count={index.count(option.filter)}
            selected={filter === option.filter}
            onclick={() => (filter = option.filter)}
          />
        {/each}
      </div>
    </div>
    {#if !filesStore.loaded}
      {#if filesStore.error}
        <EmptyState icon="failed" title={ContractCopy.filesLoadFailed}>
          <button type="button" class="btn btn-secondary" disabled={filesStore.loading} onclick={() => void filesStore.retry()}>
            {ContractCopy.filesRetry}
          </button>
        </EmptyState>
      {:else}
        <div class="flex flex-col gap-2 p-3">
          {#each [0, 1, 2, 3, 4] as i (i)}
            <div style:padding-left="{(i % 3) * ContractLayout.treeIndentStep}px"><Skeleton class="h-5 w-full" /></div>
          {/each}
        </div>
      {/if}
    {:else if isEmpty}
      <EmptyState icon="file" title={ContractCopy.filesEmptyTitle} description={isAll ? undefined : ContractCopy.filesEmptyBody} />
    {:else if showsTree}
      <TreeToolbar
        onExpandAll={() => tree.setExpanded(folderKeys)}
        onCollapseAll={() => tree.setExpanded([])}
        countLabel={fileCount(index.leaves.length)}
        disabled={folderKeys.size === 0}
      />
      <div class="flex-1 min-h-0 overflow-y-auto py-1.5">
        <TreeView {roots} state={tree} fileRow={treeRow} groupTrailing={isAll ? groupTrailing : undefined} />
      </div>
    {:else if matches.length === 0}
      <!-- The filter's own words only while no search narrows it. -->
      <EmptyState
        title={needle === '' && filter === 'errors'
          ? isAll
            ? ContractCopy.filesNoErrorsAll
            : ContractCopy.filesNoErrors
          : ContractCopy.filesNoMatch}
        description={needle === '' && filter === 'pending' ? ContractCopy.filesNoPending : undefined}
      />
    {:else}
      <div class="flex-1 min-h-0 overflow-y-auto divide-y divide-[var(--surface-border)]">
        {#each matches as file (file.id)}
          {@render listRow(file)}
        {/each}
      </div>
    {/if}
  </section>
{/snippet}

{#snippet inspector()}
  {#if navStore.selectedFile !== null}
    <InspectorCard onClose={() => (navStore.selectedFile = null)}>
      {#key fileRefKey(navStore.selectedFile)}
        <FileInspector {scope} ref={navStore.selectedFile} />
      {/key}
    </InspectorCard>
  {/if}
{/snippet}

<InspectorSplit showsInspector={navStore.selectedFile !== null} {height} list={browser} {inspector} />
