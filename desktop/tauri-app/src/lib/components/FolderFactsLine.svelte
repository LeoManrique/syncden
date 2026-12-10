<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { devicesStore } from '../stores/devices.svelte'
  import { summaryStore } from '../stores/summary.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { fillCopy, formatTimeAgo } from '@syncden/ui/utils/format'
  import { folderSizeLine } from '../utils/folders'
  import { deviceIcon, osName } from '@syncden/ui/utils/devices'
  import type { AccountDevice } from '@syncden/ui/contract/types'

  // "245 files · 268.6 MB · Changed 19m ago", then the other devices that
  // have the folder when any do: "Also on POCO F9 Ultra · seen 1h ago". When
  // the line is too long, the device part drops "seen …" first, then the
  // names. Blank, keeping its height, until the folder's summary lands.
  let { folderId }: { folderId: string } = $props()

  // The device part's forms, longest first; none when no other device has
  // the folder.
  function alsoOnForms(others: AccountDevice[], now: number): string[] {
    const first = others[0]
    if (!first) return []
    const name = devicesStore.name(first)
    const forms: string[] = []
    switch (others.length) {
      case 1: {
        const seen = formatTimeAgo(first.last_seen, now).label
        if (!first.online && seen) forms.push(fillCopy(ContractCopy.foldersAlsoOnSeen, { name, time: seen }))
        forms.push(fillCopy(ContractCopy.foldersAlsoOn, { name }))
        break
      }
      case 2:
        forms.push(fillCopy(ContractCopy.foldersAlsoOnTwo, { first: name, second: devicesStore.name(others[1]) }))
        forms.push(fillCopy(ContractCopy.foldersAlsoOnCount, { count: 2 }))
        break
      default:
        forms.push(fillCopy(ContractCopy.foldersAlsoOnMore, { first: name, count: others.length - 1 }))
        forms.push(fillCopy(ContractCopy.foldersAlsoOnCount, { count: others.length }))
    }
    return forms
  }

  // Each device on its own line, with its system and presence.
  function deviceTooltip(others: AccountDevice[], now: number): string {
    return others
      .map((device) => {
        const values = { name: devicesStore.name(device), os: osName(device.os) }
        const seen = formatTimeAgo(device.last_seen, now).label
        if (device.online || !seen) return fillCopy(ContractCopy.foldersDeviceOnline, values)
        return fillCopy(ContractCopy.foldersDeviceSeen, { ...values, time: seen })
      })
      .join('\n')
  }

  let summary = $derived(summaryStore.byFolder[folderId])
  let changed = $derived(summary?.last_changed_at ? formatTimeAgo(summary.last_changed_at, tickStore.now) : null)
  let base = $derived(
    [folderSizeLine(summary), changed?.label ? fillCopy(ContractCopy.foldersChanged, { time: changed.label }) : null]
      .filter((part): part is string => part !== null)
      .join(' · '),
  )
  let others = $derived(devicesStore.others(folderId))
  let forms = $derived(alsoOnForms(others, tickStore.now))
  let tooltip = $derived(deviceTooltip(others, tickStore.now))

  // The longest form that fits the line's width, measured off-screen;
  // nothing fits until the widths are known, so the base line shows alone.
  let width = $state(0)
  let formWidths = $state<number[]>([])
  let fitting = $derived(forms.findIndex((_, index) => (formWidths[index] ?? Infinity) <= width))
</script>

{#snippet line(devices: string)}
  <span class="inline-flex items-center gap-1.5 whitespace-nowrap">
    {#if base}
      <span title={changed?.tooltip || undefined}>{base}</span>
      <span class="text-[var(--text-faint)]">·</span>
    {/if}
    <span class="inline-flex items-center gap-[5px]">
      {#each others.slice(0, 3) as device (device.device_id)}
        <span class="relative inline-flex">
          <Icon name={deviceIcon(device.os)} class="w-[11px] h-[11px]" />
          <span
            class="absolute -right-0.5 -bottom-px w-[5px] h-[5px] rounded-full ring-1 ring-[var(--bg-secondary)]"
            style:background={device.online ? 'var(--status-success)' : 'var(--text-faint)'}
          ></span>
        </span>
      {/each}
    </span>
    <span title={tooltip}>{devices}</span>
  </span>
{/snippet}

<div class="relative min-w-0 text-[11px] text-[var(--text-muted)]" bind:clientWidth={width}>
  <!-- Clipped to nothing, so a form wider than the line never widens the
       page; a `w-max` child still reports its whole width. -->
  <div aria-hidden="true" class="absolute inset-x-0 top-0 h-0 overflow-hidden invisible pointer-events-none">
    {#each forms as form, index (index)}
      <div class="w-max" bind:offsetWidth={formWidths[index]}>{@render line(form)}</div>
    {/each}
  </div>
  {#if fitting >= 0}
    {@render line(forms[fitting])}
  {:else}
    <p class="truncate">{base || ' '}</p>
  {/if}
</div>
