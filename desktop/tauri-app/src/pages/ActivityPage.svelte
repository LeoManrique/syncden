<script lang="ts">
  import { onMount } from 'svelte'
  import ChangeList from '../lib/components/ChangeList.svelte'
  import ChangeSplit from '../lib/components/ChangeSplit.svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import FeedPlaceholder from '../lib/components/FeedPlaceholder.svelte'
  import FilterChip from '@syncden/ui/components/FilterChip.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SectionHeader from '@syncden/ui/components/SectionHeader.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { activityStore } from '../lib/stores/activity.svelte'
  import { configStore } from '../lib/stores/config.svelte'
  import { folderName } from '../lib/utils/folders'
  import { devicesStore } from '../lib/stores/devices.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { groupChanges, groupDays } from '../lib/utils/changeGrouping'
  import { fillCopy } from '@syncden/ui/utils/format'

  // The Activity page: every folder's changes, or one folder's, grouped under
  // their day, newest first, with the picked change's details beside them.
  // Pause freezes the list and counts what arrives; Clear empties what the
  // filter shows.

  // The picked change's `event_id`.
  let selection = $state<string | null>(null)

  let feed = $derived(activityStore.feed)
  let days = $derived(groupDays(groupChanges(feed.events, devicesStore.thisDeviceId), tickStore.now))
  let clearHelp = $derived(
    activityStore.folder === null
      ? ContractCopy.activityClearHelp
      : fillCopy(ContractCopy.activityClearFolderHelp, { name: configStore.nameOf(activityStore.folder) }),
  )

  // A filter change drops the pick, since the new filter may hide it.
  $effect(() => {
    void activityStore.folder
    selection = null
  })

  // Rows name the other devices that made a change.
  onMount(() => {
    devicesStore.watch()
    return () => devicesStore.unwatch()
  })
</script>

<SectionHeader
  icon="activity"
  title={ContractCopy.shellPageActivity}
  subtitle={activityStore.paused ? ContractCopy.activityPaused : ContractCopy.activitySubtitleLive}
>
  <div class="flex gap-1">
    <button
      type="button"
      class="btn btn-ghost"
      title={activityStore.paused ? ContractCopy.activityResumeHelp : ContractCopy.activityPauseHelp}
      onclick={() => activityStore.togglePaused()}
    >
      <Icon name={activityStore.paused ? 'play' : 'pause'} class="w-3.5 h-3.5" />
      <span>{activityStore.paused ? ContractCopy.activityResume : ContractCopy.activityPause}</span>
    </button>
    <button
      type="button"
      class="btn btn-ghost"
      title={clearHelp}
      disabled={feed.events.length === 0 || activityStore.clearing}
      onclick={() => void activityStore.clear()}
    >
      <Icon name="trash" class="w-3.5 h-3.5" />
      <span>{ContractCopy.activityClear}</span>
    </button>
  </div>
</SectionHeader>

{#if activityStore.clearError}
  <InlineError message={activityStore.clearError} />
{/if}

{#snippet list()}
  <div class="flex-1 min-w-0 overflow-y-auto">
    <div class="flex flex-col gap-2.5">
      {#each days as day (day.title)}
        <p class="pl-1 pt-1.5 text-xs font-medium text-[var(--text-muted)]">{day.title}</p>
        <ChangeList groups={day.groups} place={{ kind: 'activity', showsFolder: activityStore.folder === null }} bind:selection />
      {/each}
    </div>
  </div>
{/snippet}

<!-- Fills the page column's height, the list's split taking what the
     filter and the paused line leave. -->
<div class="flex-1 min-h-0 flex flex-col gap-2.5">
  <!-- One line that scrolls sideways, with no bar. -->
  <div class="shrink-0 flex gap-1.5 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
    <FilterChip label={ContractCopy.activityAllFolders} selected={activityStore.folder === null} onclick={() => activityStore.show(null)} />
    {#each configStore.folders as folder (folder.id)}
      <FilterChip label={folderName(folder)} selected={activityStore.folder === folder.id} onclick={() => activityStore.show(folder.id)} />
    {/each}
  </div>
  {#if activityStore.paused}
    <!-- "Updates paused", with " · N new" once something arrived. -->
    <div class="flex items-center gap-1.5 pl-1 text-xs text-[var(--status-warning)]">
      <span class="w-1.5 h-1.5 rounded-full bg-[var(--status-warning)] animate-pulse"></span>
      {activityStore.pendingCount > 0
        ? fillCopy(ContractCopy.activityPausedNew, { count: activityStore.pendingCount })
        : ContractCopy.activityPaused}
    </div>
  {/if}
  {#if !feed.loaded}
    <FeedPlaceholder {feed} />
  {:else if feed.events.length === 0}
    <div class="card">
      <EmptyState icon="activity" title={ContractCopy.activityEmptyTitle} description={ContractCopy.activityEmptyBody} />
    </div>
  {:else}
    <ChangeSplit events={feed.events} bind:selection showsFolder {list} />
  {/if}
</div>
