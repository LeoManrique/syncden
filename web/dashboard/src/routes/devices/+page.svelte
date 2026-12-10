<script lang="ts">
  import { onMount, tick } from 'svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import ListCard from '@syncden/ui/components/ListCard.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import { pluralize } from '@syncden/ui/utils/format'
  import DeviceRow from '@syncden/ui/account/DeviceRow.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import RemoveDeviceDialog from '#lib/components/devices/RemoveDeviceDialog.svelte'
  import { api, type Device } from '#lib/api.ts'
  import { refocusIfLost } from '@syncden/ui/web/focus.ts'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'

  // Every device signed in to the account: its system, whether it is online
  // or when it was last seen, the folders it syncs, and Remove, which asks
  // first in a dialog that says what happens.

  const devices = new Loader(api.devices)

  // The device whose removal is being confirmed, and the line that says the
  // last removal went through.
  let removing = $state<Device | null>(null)
  let notice = $state('')

  onMount(() => {
    void devices.load()
  })

  // The list reloads without the device; the dialog has handed focus back to
  // its row's Remove, which goes with the row, so focus moves to the heading.
  async function removed(name: string) {
    notice = `${name} was removed.`
    await devices.load()
    await tick()
    refocusIfLost()
  }
</script>

<PageColumn>
  <PageHeader title="Devices" description="The computers and phones signed in to your account." />

  <p class="sr-only" role="status">{notice}</p>

  {#if devices.failure}
    <LoadFailed failure={devices.failure} what="Your devices" onRetry={() => void devices.load()} />
  {:else if devices.data}
    {@const list = devices.data}
    <ListCard icon="device" title="Your devices" subtitle={pluralize(list.length, 'device')}>
      {#each list as device (device.device_id)}
        <DeviceRow {device} showFolders>
          {#snippet trailing()}
            <button
              type="button"
              class="btn btn-secondary shrink-0"
              onclick={() => {
                notice = ''
                removing = device
              }}
            >
              Remove
            </button>
          {/snippet}
        </DeviceRow>
      {:else}
        <EmptyState icon="device" title="No devices yet" description="Sign in to Syncden on a computer or phone to start syncing." />
      {/each}
    </ListCard>
  {:else}
    <LoadingCard />
  {/if}
</PageColumn>

{#if removing}
  <RemoveDeviceDialog device={removing} onClose={() => (removing = null)} onRemoved={(name) => void removed(name)} />
{/if}
