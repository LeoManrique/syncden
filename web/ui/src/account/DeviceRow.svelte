<script lang="ts">
  import type { Snippet } from 'svelte'
  import Icon from '../components/Icon.svelte'
  import { ContractCopy } from '../contract/copy'
  import { tickStore } from '../stores/tick.svelte.ts'
  import { deviceIcon } from '../utils/devices'
  import { joinNames } from '../utils/format'
  import type { Device } from './types.ts'
  import { deviceName, lastSeenOf, systemOf } from './devices.ts'

  // One device: its mark, name, system and when it was last seen, an Online
  // badge while it is, optionally the address it last reached the relay from
  // and the folders it syncs, and an action at the end of the row.
  interface Props {
    device: Device
    showAddress?: boolean
    showFolders?: boolean
    trailing?: Snippet
  }

  let { device, showAddress = false, showFolders = false, trailing }: Props = $props()

  let name = $derived(deviceName(device.hostname, device.os))
  let details = $derived(
    [systemOf(device.os), device.online ? null : lastSeenOf(device, tickStore.now), showAddress && device.ip_address ? device.ip_address : null]
      .filter((part) => part !== null)
      .join(' · '),
  )
</script>

<div class="px-4 py-3 flex items-center gap-3">
  <span class="w-8 h-8 shrink-0 rounded-[var(--radius-sm)] flex items-center justify-center bg-[var(--surface-hover)] text-[var(--text-secondary)]">
    <Icon name={deviceIcon(device.os)} class="w-4 h-4" />
  </span>
  <div class="min-w-0 flex-1 flex flex-col">
    <span class="text-[13px] font-medium text-[var(--text-primary)] truncate">{name}</span>
    {#if details}
      <span class="text-[12px] text-[var(--text-muted)] [overflow-wrap:anywhere]">{details}</span>
    {/if}
    {#if showFolders}
      <span class="text-[12px] text-[var(--text-muted)] [overflow-wrap:anywhere]">
        {device.folders.length === 0 ? ContractCopy.devicesNoFolders : `Syncs ${joinNames(device.folders)}`}
      </span>
    {/if}
  </div>
  {#if device.online}
    <span class="badge badge-success shrink-0">{ContractCopy.devicesOnline}</span>
  {/if}
  {@render trailing?.()}
</div>
