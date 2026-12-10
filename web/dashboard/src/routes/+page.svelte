<script lang="ts">
  import { onMount } from 'svelte'
  import { resolve } from '$app/paths'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import ListCard from '@syncden/ui/components/ListCard.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { pluralize } from '@syncden/ui/utils/format'
  import ChangeRow from '@syncden/ui/account/ChangeRow.svelte'
  import DeviceRow from '@syncden/ui/account/DeviceRow.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import HealthCard from '#lib/components/home/HealthCard.svelte'
  import StorageCard from '#lib/components/home/StorageCard.svelte'
  import { api } from '#lib/api.ts'
  import { healthOf } from '#lib/health.ts'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'

  // Home: whether the account needs anything and what fixes it, the storage
  // against the plan, the devices, and the latest changes across folders.
  // Every figure links to its page or carries its action.

  const home = new Loader(api.home)

  onMount(() => {
    void home.load()
  })
</script>

<PageColumn>
  <PageHeader title="Home" />

  {#if home.failure}
    <LoadFailed failure={home.failure} what="Home" onRetry={() => void home.load()} />
  {:else if home.data}
    {@const data = home.data}
    <HealthCard health={healthOf(data, tickStore.now)} />
    <StorageCard home={data} />

    <ListCard icon="device" title="Devices" subtitle="{data.devices.length} of {pluralize(data.plan.max_devices, 'device')}">
      {#snippet trailing()}
        <a href={resolve('/devices')} class="text-[13px] text-[var(--accent-primary)] hover:underline">Manage</a>
      {/snippet}
      {#each data.devices as device (device.device_id)}
        <DeviceRow {device} />
      {:else}
        <EmptyState icon="device" title="None signed in" description="The computers and phones you sign in to Syncden on appear here." />
      {/each}
    </ListCard>

    <ListCard icon="history" title="Recent changes">
      {#each data.recent_changes as change (`${change.folder_id}/${change.identity_id}`)}
        <ChangeRow {change} />
      {:else}
        <EmptyState icon="history" title="No changes yet" description="Files your devices add, edit or delete show here." />
      {/each}
    </ListCard>
  {:else}
    <div class="card p-5 flex items-center gap-4" role="status" aria-label="Loading">
      <Skeleton class="w-12 h-12 rounded-full" />
      <div class="flex-1 flex flex-col gap-2">
        <Skeleton class="h-5 w-2/3" />
        <Skeleton class="h-4 w-1/2" />
      </div>
    </div>
    <div class="card p-5 flex flex-col gap-3">
      <Skeleton class="h-4 w-1/3" />
      <Skeleton class="h-2.5 w-full" />
    </div>
  {/if}
</PageColumn>
