<script lang="ts">
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import ListCard from '@syncden/ui/components/ListCard.svelte'
  import SectionHeader from '@syncden/ui/components/SectionHeader.svelte'
  import StatusLead from '../lib/components/StatusLead.svelte'
  import StatusPill from '@syncden/ui/components/StatusPill.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import {
    downloadRowStyle,
    failReasonLabel,
    queueEventStyles,
    queuePillFor,
    type StatusStyle,
  } from '../lib/config/statusConfig'
  import { configStore } from '../lib/stores/config.svelte'
  import { navStore } from '../lib/stores/nav.svelte'
  import { isRetrying, isTooLarge, queueStore, type QueueEntry } from '../lib/stores/queue.svelte'
  import { relayStore } from '../lib/stores/relay.svelte'
  import { basename, dirname, formatSize } from '@syncden/ui/utils/format'
  import { folderLocation } from '../lib/components/inspector'

  // Sync details: the transfers the sync service keeps retrying, then the
  // uploads too large for the plan, then those moving or waiting, both
  // directions together. The daemon retries on its own and reports a status
  // per row, so there is no retry button and no byte progress.
  let failed = $derived(queueStore.entries.filter((entry) => isRetrying(entry.status, entry.failReason)))
  let tooLarge = $derived(queueStore.entries.filter((entry) => isTooLarge(entry.status, entry.failReason)))
  let active = $derived(
    queueStore.entries.filter((entry) => !isRetrying(entry.status, entry.failReason) && !isTooLarge(entry.status, entry.failReason)),
  )
  let relayStatus = $derived(relayStore.status?.status)
  // Nothing moves until the relay answers.
  let activeTitle = $derived(relayStatus === 'connected' ? ContractCopy.syncDetailsActiveTitle : ContractCopy.syncDetailsWaitingTitle)
  // Only a connection that comes back on its own promises the files go on
  // their own; a stopped relay (an account error) says why on Home.
  let activeSubtitle = $derived(
    relayStatus === 'offline' || relayStatus === 'connecting' || relayStatus === 'disconnected'
      ? ContractCopy.syncDetailsWaitingSubtitle
      : undefined,
  )

  const failedStyle: StatusStyle = {
    label: ContractCopy.syncDetailsRetrying,
    color: 'var(--status-error)',
    bgColor: 'var(--status-error-bg)',
    icon: 'failed',
  }

  const tooLargeStyle: StatusStyle = {
    label: ContractCopy.tooLarge,
    color: 'var(--status-warning)',
    bgColor: 'var(--status-warning-bg)',
    icon: 'alert',
  }

  function styleOf(entry: QueueEntry): StatusStyle {
    return entry.direction.kind === 'upload' ? queueEventStyles[entry.direction.event] : downloadRowStyle
  }

  // Where a row's file sits: its folder's name, then the directory inside it.
  function location(entry: QueueEntry): string {
    return folderLocation(configStore.nameOf(entry.folderId), dirname(entry.path))
  }

  // "Modify · tesis › chapters · 2.4 MB".
  function transferDetail(entry: QueueEntry): string {
    const parts = [styleOf(entry).label, location(entry)]
    if (entry.size !== null && entry.size > 0) parts.push(formatSize(entry.size))
    return parts.join(' · ')
  }

  // "tesis › chapters · Upload · Storage full": where, which way, and why
  // it failed when the daemon recorded it, else that it is retrying.
  function failedDetail(entry: QueueEntry): string {
    const direction = entry.direction.kind === 'upload' ? ContractCopy.syncDetailsUpload : ContractCopy.queueDownload
    const reason = entry.failReason
      ? failReasonLabel(entry.failReason, relayStore.status?.max_file_size)
      : ContractCopy.syncDetailsRetrying
    return [location(entry), direction, reason].join(' · ')
  }
</script>

<SectionHeader icon="sync" title={ContractCopy.shellPageSyncDetails} subtitle={queueStore.summary} />

{#if failed.length > 0}
  <ListCard icon="alert" title={ContractCopy.syncDetailsFailedTitle} subtitle={ContractCopy.syncDetailsFailedSubtitle}>
    <!-- A transfer the sync service keeps retrying: what it is, where, which
         way, why, and the way to the file. There is no retry command: the
         daemon retries on its own. -->
    {#each failed as entry (entry.id)}
      {@render stuckRow(entry, failedStyle)}
    {/each}
  </ListCard>
{/if}

{#if tooLarge.length > 0}
  <ListCard icon="alert" title={ContractCopy.syncDetailsTooLargeTitle} subtitle={ContractCopy.syncDetailsTooLargeSubtitle}>
    <!-- An upload parked over the plan's per-file limit: the failed row's
         shape, in the warning tone, with the limit in its detail line. -->
    {#each tooLarge as entry (entry.id)}
      {@render stuckRow(entry, tooLargeStyle)}
    {/each}
  </ListCard>
{/if}

{#if active.length > 0}
  <ListCard icon="sync" title={activeTitle} subtitle={activeSubtitle}>
    <!-- A transfer moving or waiting: its name, which way and where, and its
         status. No bar: the daemon reports a status per row, not bytes moved. -->
    {#each active as entry (entry.id)}
      {@const pill = queuePillFor(entry.status)}
      <div class="flex items-center gap-3 px-4 py-[9px]">
        <StatusLead style={styleOf(entry)} />
        {@render names(entry, transferDetail(entry), false)}
        <StatusPill label={pill.label} color={pill.color} bgColor={pill.bgColor} dot={pill.dot} />
      </div>
    {/each}
  </ListCard>
{/if}

{#if failed.length === 0 && tooLarge.length === 0 && active.length === 0}
  <div class="card">
    <EmptyState icon="check" title={ContractCopy.queueEmpty} description={ContractCopy.syncDetailsEmptyBody} />
  </div>
{/if}

<!-- A row that does not move on its own: its lead, its names over where,
     which way and why, and the way to the file while its folder is still
     configured. -->
{#snippet stuckRow(entry: QueueEntry, style: StatusStyle)}
  <div class="flex items-center gap-3 px-4 py-[9px]">
    <span class="shrink-0 flex" title={style.label}><StatusLead {style} /></span>
    {@render names(entry, failedDetail(entry), true)}
    {#if configStore.folders.some((f) => f.id === entry.folderId)}
      <button type="button" class="btn btn-ghost shrink-0" onclick={() => navStore.showFile({ folderId: entry.folderId, path: entry.path })}>
        {ContractCopy.syncDetailsShowFile}
      </button>
    {/if}
  </div>
{/snippet}

<!-- A row's file name over its detail line; a failed row's detail may wrap
     to a second line. -->
{#snippet names(entry: QueueEntry, detail: string, wraps: boolean)}
  <div class="flex-1 min-w-0 flex flex-col gap-0.5">
    <span class="text-[13px] text-[var(--text-primary)] truncate" title={entry.path}>{basename(entry.path)}</span>
    <span class="text-[11px] text-[var(--text-muted)] {wraps ? 'line-clamp-2' : 'truncate'}">{detail}</span>
  </div>
{/snippet}
