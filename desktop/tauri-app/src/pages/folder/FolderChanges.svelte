<script lang="ts">
  import { onMount } from 'svelte'
  import ChangeList from '../../lib/components/ChangeList.svelte'
  import ChangeSplit from '../../lib/components/ChangeSplit.svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import FeedPlaceholder from '../../lib/components/FeedPlaceholder.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { ContractPolicy } from '@syncden/ui/contract/policy'
  import { changesStore, showActivity } from '../../lib/stores/activity.svelte'
  import { devicesStore } from '../../lib/stores/devices.svelte'
  import { groupChanges } from '../../lib/utils/changeGrouping'

  // A folder page's Changes tab: the folder's latest `changesTabGroups`
  // changes from any device, the picked change's details beside them, and a
  // link to the rest on the Activity page. It opens the store on its folder
  // and closes it when it goes.
  let { folderId }: { folderId: string } = $props()

  // The picked change's `event_id`.
  let selection = $state<string | null>(null)

  let feed = $derived(changesStore.feed)
  let ready = $derived(feed.folder === folderId && feed.loaded)
  let shown = $derived(groupChanges(feed.events, devicesStore.thisDeviceId).slice(0, ContractPolicy.changesTabGroups))
  // More than the tab shows, or a feed as long as a read brings: the daemon
  // may hold more.
  let more = $derived.by(() => {
    const shownCount = shown.reduce((sum, group) => sum + group.events.length, 0)
    return feed.events.length > shownCount || feed.events.length >= ContractPolicy.activityRingCap
  })

  onMount(() => {
    void changesStore.open(folderId)
    return () => changesStore.close(folderId)
  })
</script>

{#snippet list()}
  <div class="flex-1 min-w-0 overflow-y-auto">
    <ChangeList groups={shown} place={{ kind: 'folderPage' }} bind:selection />
  </div>
{/snippet}

<div class="flex flex-col gap-2.5">
  {#if !ready}
    <FeedPlaceholder {feed} />
  {:else}
    {#if shown.length === 0}
      <div class="card">
        <EmptyState icon="activity" title={ContractCopy.activityChangesEmptyTitle} description={ContractCopy.activityChangesEmptyBody} />
      </div>
    {:else}
      <ChangeSplit
        events={shown.flatMap((g) => g.events)}
        bind:selection
        showsFolder={false}
        height={ContractLayout.fileBrowserHeight}
        {list}
      />
    {/if}
    {#if more}
      <button
        type="button"
        class="self-start pl-1 text-xs font-medium text-[var(--accent-primary)] hover:underline"
        onclick={() => showActivity(folderId)}
      >
        {ContractCopy.activitySeeAll}
      </button>
    {/if}
  {/if}
</div>
