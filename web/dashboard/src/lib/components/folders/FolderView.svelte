<script lang="ts">
  import { onMount } from 'svelte'
  import { resolve } from '$app/paths'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import ListCard from '@syncden/ui/components/ListCard.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatSize } from '@syncden/ui/utils/format'
  import ChangeRow from '@syncden/ui/account/ChangeRow.svelte'
  import DeviceRow from '@syncden/ui/account/DeviceRow.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import StorageBar from '@syncden/ui/account/StorageBar.svelte'
  import StorageLegend from '@syncden/ui/account/StorageLegend.svelte'
  import { api } from '../../api.ts'
  import { folderFacts, unsyncedNote } from '../../folders.ts'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import { folderSegments, folderTotal } from '@syncden/ui/account/storage.ts'

  // One folder's page: what it stores, split as Home splits the account's,
  // against everything the account stores; the devices that sync it; and
  // its latest changes; with no device, when Syncden deletes its copy. The
  // route mounts one per folder id, so the page never shows one folder's
  // data under another's name.
  let { folderId }: { folderId: string } = $props()

  const folder = new Loader(() => api.folder(folderId))

  onMount(() => {
    void folder.load()
  })
</script>

<PageHeader
  title={folderId}
  description={folder.data ? folderFacts(folder.data.folder, folder.data.used_bytes, tickStore.now).join(' · ') : undefined}
/>

{#if folder.failure}
  <LoadFailed
    failure={folder.failure}
    what="This folder"
    notFoundDescription="It isn’t on your account, or it was removed."
    onRetry={() => void folder.load()}
  >
    {#snippet notFound()}
      <a href={resolve('/folders')} class="btn btn-secondary mt-4">See your folders</a>
    {/snippet}
  </LoadFailed>
{:else if folder.data}
  {@const data = folder.data}
  {@const total = folderTotal(data.folder)}
  {@const segments = folderSegments(data.folder)}
  <section class="card p-5 phone:p-4 flex flex-col gap-3">
    <h2 class="text-[15px] font-semibold text-[var(--text-primary)]">Storage</h2>
    <p class="text-[13px] text-[var(--text-secondary)]">
      <span class="text-[var(--text-primary)] font-semibold tabular-nums">{formatSize(total)}</span>
      <span class="text-[var(--text-muted)]"> of the <span class="tabular-nums">{formatSize(data.used_bytes)}</span> your account stores</span>
    </p>
    <StorageBar {segments} total={data.used_bytes} label="{formatSize(total)} of {formatSize(data.used_bytes)}" />
    {#if segments.length > 0}
      <StorageLegend {segments} folderHref={(id) => resolve('/folders/[id]', { id })} />
    {:else}
      <p class="text-[12px] text-[var(--text-muted)]">Nothing is stored yet.</p>
    {/if}
  </section>

  <ListCard icon="device" title="Devices">
    {#each data.devices as device (device.device_id)}
      <DeviceRow {device} />
    {:else}
      <EmptyState icon="device" title="No device syncs it" description={unsyncedNote(data.folder.deletes_at, navigator.language)} />
    {/each}
  </ListCard>

  <ListCard icon="history" title="Recent changes">
    {#each data.recent_changes as change (change.identity_id)}
      <ChangeRow {change} inFolder />
    {:else}
      <EmptyState icon="history" title="No changes yet" description="Files your devices add, edit or delete in it show here." />
    {/each}
  </ListCard>
{:else}
  <div class="card p-5 flex flex-col gap-3" role="status" aria-label="Loading">
    <Skeleton class="h-4 w-1/3" />
    <Skeleton class="h-2.5 w-full" />
  </div>
{/if}
