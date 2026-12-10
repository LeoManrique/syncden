<script lang="ts">
  import { onMount } from 'svelte'
  import FileBrowser from './files/FileBrowser.svelte'
  import FolderChanges from './folder/FolderChanges.svelte'
  import FolderOptions from './folder/FolderOptions.svelte'
  import FolderStateLabel from '../lib/components/FolderStateLabel.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineBanner from '../lib/components/InlineBanner.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import MiddleText from '@syncden/ui/components/MiddleText.svelte'
  import SegmentedPicker from '@syncden/ui/components/SegmentedPicker.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { watchStatusExplanation } from '../lib/config/statusConfig'
  import { configStore, mutationTarget } from '../lib/stores/config.svelte'
  import { devicesStore } from '../lib/stores/devices.svelte'
  import { folderMark } from '../lib/stores/folderState'
  import { folderTabs, navStore } from '../lib/stores/nav.svelte'
  import { platformStore } from '../lib/stores/platform.svelte'
  import { queueStore } from '../lib/stores/queue.svelte'
  import { summaryStore } from '../lib/stores/summary.svelte'
  import { watchStatusStore } from '../lib/stores/watchStatus.svelte'
  import { folderName, folderSizeLine, openFolder } from '../lib/utils/folders'
  import { folderScope } from '../lib/utils/fileIndex'
  import { fillCopy } from '@syncden/ui/utils/format'

  // A folder's page: the header (name, state, facts, path, Pause or Resume and
  // Open) over the Files, Changes and Options tabs, with banners for what needs
  // the user. The tab is the navigator's; the page closes with the folder.
  let { folderId }: { folderId: string } = $props()

  let folder = $derived(configStore.folders.find((f) => f.id === folderId))
  // From the id, not the config's row, so a config write never hands the
  // Files tab a new scope.
  let scope = $derived(folderScope(folderId))
  let mark = $derived(folderMark(folderId))
  let watch = $derived(watchStatusStore.statuses[folderId])
  let paused = $derived(watch?.status === 'paused')
  let sizeLine = $derived(folderSizeLine(summaryStore.byFolder[folderId]))
  let target = $derived(mutationTarget.folder(folderId))
  let busy = $derived(configStore.isBusy(target))
  let error = $derived(configStore.mutationErrors[target] ?? null)
  let explanation = $derived(watchStatusExplanation(watch?.status, watch?.reason))
  let onlyScans = $derived(watch?.status === 'degraded' || watch?.status === 'unarmed')
  let tabOptions = folderTabs.map(({ tab, title }) => ({ value: tab, label: title }))
  // The queue's banners follow the mark: a paused, unwatchable or stopped
  // folder says that instead. Failed and too-large rows each get their own,
  // both showing when both apply.
  let rows = $derived(queueStore.rows(folderId))
  let showsQueueBanners = $derived(mark.kind === 'failed' || mark.kind === 'tooLarge')

  // The Options tab lists the folder's devices, and the delete's question
  // counts them.
  onMount(() => {
    devicesStore.watch()
    return () => devicesStore.unwatch()
  })
</script>

<!-- A queue banner's way to Sync details, where its rows are listed. -->
{#snippet showDetails()}
  <button type="button" class="text-xs font-medium text-[var(--accent-primary)] hover:underline" onclick={() => navStore.push('syncDetails')}>
    {ContractCopy.folderPageShow}
  </button>
{/snippet}

{#if folder}
  <div class="flex flex-col gap-5">
    <div class="flex flex-col gap-3">
      <div class="flex items-start gap-4">
        <div class="flex-1 min-w-0 flex flex-col gap-1.5">
          <MiddleText text={folderName(folder)} tail={8} class="text-[21px] leading-tight font-semibold text-[var(--text-primary)]" />
          <div class="flex items-center gap-1.5 min-w-0 text-xs text-[var(--text-muted)]">
            <FolderStateLabel {mark} />
            {#if sizeLine}
              <span class="text-[var(--text-faint)]">·</span>
              <span class="truncate">{sizeLine}</span>
            {/if}
          </div>
          <MiddleText text={folder.path} tail={24} class="text-[11px] text-[var(--text-faint)] select-text" />
        </div>
        <!-- Resume in the accent, since it is the way out; off while the
             folder's Pause or Resume is out. -->
        <div class="flex items-center gap-2 shrink-0">
          {#if paused}
            <button type="button" class="btn btn-primary" disabled={busy} onclick={() => void configStore.setPaused([folderId], false)}>
              <Icon name="play" class="w-3 h-3" />{ContractCopy.homeResume}
            </button>
          {:else}
            <button type="button" class="btn btn-secondary" disabled={busy} onclick={() => void configStore.setPaused([folderId], true)}>
              <Icon name="pause" class="w-3 h-3" />{ContractCopy.foldersPause}
            </button>
          {/if}
          <button type="button" class="btn btn-secondary" onclick={() => openFolder(folderId)}>
            <Icon name="external" class="w-3 h-3" />{platformStore.openFolderLabel}
          </button>
        </div>
      </div>
      {#if error}
        <InlineError message={error} />
      {/if}
      {#if explanation}
        <InlineBanner kind={onlyScans ? 'warning' : 'error'} icon="alert" message={explanation} />
      {/if}
      {#if showsQueueBanners && rows.retrying > 0}
        <InlineBanner
          kind="error"
          icon="alert"
          message={rows.retrying === 1 ? ContractCopy.folderPageFailedOne : fillCopy(ContractCopy.folderPageFailed, { count: rows.retrying })}
          trailing={showDetails}
        />
      {/if}
      {#if showsQueueBanners && rows.tooLarge > 0}
        <InlineBanner
          kind="warning"
          icon="alert"
          message={rows.tooLarge === 1 ? ContractCopy.folderPageTooLargeOne : fillCopy(ContractCopy.folderPageTooLarge, { count: rows.tooLarge })}
          trailing={showDetails}
        />
      {/if}
    </div>
    <div style:max-width="{ContractLayout.folderTabsWidth}px">
      <SegmentedPicker options={tabOptions} bind:selection={navStore.folderTab} />
    </div>
    {#if navStore.folderTab === 'files'}
      <FileBrowser {scope} height={ContractLayout.fileBrowserHeight} />
    {:else if navStore.folderTab === 'changes'}
      <FolderChanges folderId={folder.id} />
    {:else}
      <FolderOptions {folder} />
    {/if}
  </div>
{/if}
