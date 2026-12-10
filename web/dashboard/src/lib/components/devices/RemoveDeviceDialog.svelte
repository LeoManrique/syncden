<script lang="ts">
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import { api, ApiError, type Device } from '../../api.ts'
  import { deviceName } from '@syncden/ui/account/devices.ts'

  // Remove, confirmed: what happens to the device and to its files, then the
  // removal. A device already gone counts as removed. The host mounts it per
  // removal and unmounts it on close; while the removal is out the sheet
  // stays, so its answer, an error included, is seen.
  interface Props {
    device: Device
    onClose: () => void
    /** Called once the device is off the account, with its name. */
    onRemoved: (name: string) => void
  }

  let { device, onClose, onRemoved }: Props = $props()

  let sheet: SheetContainer | undefined = $state()
  let removing = $state(false)
  let error = $state<string | null>(null)

  let name = $derived(deviceName(device.hostname, device.os))

  async function remove() {
    removing = true
    error = null
    try {
      await api.removeDevice(device.device_id)
    } catch (err) {
      if (!(err instanceof ApiError) || err.status !== 404) {
        removing = false
        if (err instanceof ApiError && err.status === 401) return
        error =
          err instanceof ApiError && err.unreachable
            ? 'Couldn’t reach Syncden. Check your connection and try again.'
            : `Couldn’t remove ${name}. Try again.`
        return
      }
    }
    onRemoved(name)
    sheet?.close()
  }
</script>

<SheetContainer bind:this={sheet} title="Remove {name}?" busy={removing} {onClose}>
  <p class="text-[13px] text-[var(--text-secondary)]">
    {name} leaves your account and frees its place in your device limit. Syncden on it is signed out the next time
    it connects, and stops syncing. Its files stay on it.
  </p>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Syncden keeps the folders no other device syncs for 7 days, then deletes its copy of them. Signing in on it again
    adds it back, if your device limit has room, and keeps them.
  </p>
  {#if error}
    <InlineError message={error} />
  {/if}
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" onclick={() => sheet?.close()} disabled={removing}>Cancel</button>
    <button type="button" class="btn btn-danger" onclick={remove} disabled={removing}>
      {removing ? 'Removing…' : 'Remove device'}
    </button>
  {/snippet}
</SheetContainer>
