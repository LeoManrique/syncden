<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InspectorGroup from './InspectorGroup.svelte'
  import InspectorHeader from './InspectorHeader.svelte'
  import KeyValueRow from '@syncden/ui/components/KeyValueRow.svelte'
  import StatusPill from '@syncden/ui/components/StatusPill.svelte'
  import { inspectorLocation } from './inspector'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { FileEventType, type FileEventInfo } from '@syncden/ui/contract/types'
  import { activityEventStyles } from '../config/statusConfig'
  import { configStore } from '../stores/config.svelte'
  import { devicesStore } from '../stores/devices.svelte'
  import { navStore } from '../stores/nav.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { basename, formatDateTime, formatSize, formatTimeAgo } from '@syncden/ui/utils/format'

  // The picked change as the feed recorded it: what happened to which item,
  // when, on which device, and its size then. "Show in Files" opens the file
  // as it is now, when the change didn't delete it and this device syncs it.
  interface Props {
    event: FileEventInfo
    // The Activity page names the folder; a folder's own page doesn't.
    showsFolder: boolean
  }

  let { event, showsFolder }: Props = $props()

  let device = $derived(devicesStore.deviceLabel(event.from_device ?? devicesStore.thisDeviceId))
  let ago = $derived(formatTimeAgo(event.created_at, tickStore.now))
  let kind = $derived(activityEventStyles[event.event_type])
  // A delete records no size, and a directory has none of its own.
  let hasSize = $derived(!event.is_directory && event.event_type !== FileEventType.Deleted)
  // A file this device still syncs, and that the change didn't delete.
  let showsFile = $derived(hasSize && configStore.folders.some((f) => f.id === event.sync_folder))
</script>

<!-- One end of a rename, its whole path from the folder's top under its
     title: wrapped, never cut, so the two read one over the other. -->
{#snippet renamePath(title: string, path: string)}
  <InspectorGroup {title}>
    <p class="text-xs text-[var(--text-secondary)] break-words select-text">{path}</p>
  </InspectorGroup>
{/snippet}

<div class="flex flex-col gap-4">
  <InspectorHeader
    icon={event.is_directory ? 'folder' : 'file'}
    name={basename(event.relative_path)}
    location={inspectorLocation(event.relative_path)}
  />
  <div class="flex">
    <StatusPill label={kind.label} color={kind.color} bgColor={kind.bgColor} />
  </div>
  <div class="flex flex-col gap-1.5">
    <KeyValueRow label={ContractCopy.changeWhen} value={formatDateTime(event.created_at)} tooltip={ago.label} />
    <KeyValueRow label={ContractCopy.changeDevice} value={device.short} tooltip={device.full} />
    {#if showsFolder}
      <KeyValueRow label={ContractCopy.changeFolder} value={configStore.nameOf(event.sync_folder)} />
    {/if}
    {#if hasSize}
      <KeyValueRow label={ContractCopy.filesSize} value={formatSize(event.file_size)} />
    {/if}
  </div>
  {#if event.event_type === FileEventType.Renamed && event.old_path}
    <div class="flex flex-col gap-2.5">
      {@render renamePath(ContractCopy.changeRenamedFrom, event.old_path)}
      {@render renamePath(ContractCopy.changeRenamedTo, event.relative_path)}
    </div>
  {/if}
  {#if showsFile}
    <button
      type="button"
      class="btn btn-secondary w-full"
      onclick={() => navStore.showFile({ folderId: event.sync_folder, path: event.relative_path })}
    >
      <Icon name="file" class="w-3 h-3" />{ContractCopy.changeShowInFiles}
    </button>
  {/if}
</div>
