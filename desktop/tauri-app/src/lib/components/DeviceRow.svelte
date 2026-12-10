<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import MiddleText from '@syncden/ui/components/MiddleText.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { configStore } from '../stores/config.svelte'
  import { devicesStore } from '../stores/devices.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { deviceIcon, osName } from '@syncden/ui/utils/devices'
  import { fillCopy, formatTimeAgo, joinNames } from '@syncden/ui/utils/format'
  import type { AccountDevice } from '@syncden/ui/contract/types'

  // A device of the account: its glyph, name, system and presence. With
  // `showsFolders` a third line names the folders it syncs, or says it syncs
  // none.
  let { device, showsFolders = false }: { device: AccountDevice; showsFolders?: boolean } = $props()

  let name = $derived(devicesStore.name(device))

  // "macOS", or "Android · Last seen 2h ago" while offline.
  let detail = $derived.by(() => {
    const seen = formatTimeAgo(device.last_seen, tickStore.now).label
    if (device.online || device.this_device || !seen) return osName(device.os)
    return `${osName(device.os)} · ${fillCopy(ContractCopy.devicesLastSeen, { time: seen })}`
  })

  // "tesis, Photos and 2 more" by name, or "No folders". A folder this
  // device doesn't sync shows its ID.
  let folders = $derived.by(() => {
    const names = device.folder_ids
      .map((id) => configStore.nameOf(id))
      .sort((a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' }))
    return names.length === 0 ? ContractCopy.devicesNoFolders : joinNames(names)
  })
</script>

<div class="flex items-center gap-3 px-4 py-[9px]">
  <span
    class="w-7 h-7 shrink-0 rounded-[var(--radius-sm)] bg-[var(--surface-hover)] flex items-center justify-center text-[var(--text-secondary)]"
  >
    <Icon name={deviceIcon(device.os)} class="w-[13px] h-[13px]" />
  </span>
  <div class="flex-1 min-w-0 flex flex-col gap-0.5">
    <MiddleText text={name} tail={8} class="text-[13px] text-[var(--text-primary)]" />
    <p class="truncate text-[11px] text-[var(--text-muted)]">{detail}</p>
    {#if showsFolders}
      <p class="truncate text-[11px] text-[var(--text-muted)]" title={folders}>{folders}</p>
    {/if}
  </div>
  {#if device.this_device}
    <span class="badge badge-neutral">{ContractCopy.devicesThisDevice}</span>
  {:else if device.online}
    <span class="badge badge-success">{ContractCopy.devicesOnline}</span>
  {:else}
    <span class="badge badge-neutral">{ContractCopy.devicesOffline}</span>
  {/if}
</div>
