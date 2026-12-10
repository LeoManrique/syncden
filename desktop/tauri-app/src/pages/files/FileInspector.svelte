<script lang="ts">
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import IndeterminateBar from '@syncden/ui/components/IndeterminateBar.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import InspectorGroup from '../../lib/components/InspectorGroup.svelte'
  import InspectorHeader from '../../lib/components/InspectorHeader.svelte'
  import KeyValueRow from '@syncden/ui/components/KeyValueRow.svelte'
  import StatusPill from '@syncden/ui/components/StatusPill.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { failReasonLabel, fileStatusStyle } from '../../lib/config/statusConfig'
  import { devicesStore } from '../../lib/stores/devices.svelte'
  import { deleteQuestion, filesStore } from '../../lib/stores/files.svelte'
  import { navStore } from '../../lib/stores/nav.svelte'
  import { platformStore } from '../../lib/stores/platform.svelte'
  import { relayStore } from '../../lib/stores/relay.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { basename, formatDateTime, formatSize, formatTimeAgo } from '@syncden/ui/utils/format'
  import { fileRefKey, filterMatches, sameFileRef, type FileRef, type FileScope } from '../../lib/utils/fileIndex'
  import { fileLocation, revealFile } from './files'
  import { FailReason, FileStatus } from '@syncden/ui/contract/types'

  // A file browser's inspector content: the picked file on this device, its
  // last transfer, and its actions. "Delete on every device" needs a
  // relay-side record. The caller keys it by `ref`, so a new pick starts fresh.
  let { scope, ref }: { scope: FileScope; ref: FileRef } = $props()

  let file = $derived(filesStore.index.file(ref))
  let remote = $derived(filesStore.remote[fileRefKey(ref)])
  let onRelay = $derived(remote !== undefined && remote.remote_hash !== '')
  let synced = $derived(remote ? formatTimeAgo(remote.synced_at, tickStore.now) : null)
  let moving = $derived(file?.status === FileStatus.Uploading || file?.status === FileStatus.Downloading)
  let deleteBusy = $derived(
    filesStore.isDeleting(ref) || remote?.status === FileStatus.PendingDelete || file?.status === FileStatus.PendingDelete,
  )
  let deleteError = $derived(filesStore.deleteErrors[fileRefKey(ref)] ?? null)

  let confirmingDelete = $state(false)

  // An accepted delete closes the inspector; the file leaves the list on
  // the daemon's push.
  async function confirmDelete() {
    if ((await filesStore.delete(ref)) && sameFileRef(navStore.selectedFile, ref)) navStore.selectedFile = null
  }

  function cancelDelete() {
    confirmingDelete = false
    filesStore.dismissDeleteError(ref)
  }
</script>

{#if !file}
  <EmptyState icon="file" title={ContractCopy.filesNotFoundTitle} description={ContractCopy.filesNotFoundBody} />
{:else}
  {@const style = fileStatusStyle(file)}
  <div class="flex flex-col gap-4">
    <InspectorHeader icon="file" name={basename(ref.path)} location={fileLocation(ref, scope)} />
    <div class="flex items-center gap-2">
      <StatusPill label={style.label} color={style.color} bgColor={style.bgColor} />
      <!-- The daemon reports a status per transfer, not bytes moved, so a
           moving file gets a bar without a percentage. -->
      {#if moving}
        <div class="w-full max-w-[140px]"><IndeterminateBar /></div>
      {/if}
    </div>
    {#if filterMatches('errors', file.status)}
      <!-- Why the file fails when the daemon recorded it, the daemon's own
           error under it; a file too large for the plan waits, so it reads
           in the warning colours. -->
      {@const reason = file.fail_reason}
      {@const tone = reason === FailReason.FileTooLarge ? 'warning' : 'error'}
      <div class="p-2.5 rounded-[var(--radius-sm)] flex flex-col gap-1" style:background-color="var(--status-{tone}-bg)">
        <p class="text-xs font-medium" style:color="var(--status-{tone})">
          {reason ? failReasonLabel(reason, relayStore.status?.max_file_size) : ContractCopy.filesFailedTitle}
        </p>
        <p class="text-[11px] text-[var(--text-secondary)]">
          {reason === FailReason.FileTooLarge ? ContractCopy.filesTooLargeBody : ContractCopy.filesFailedBody}
        </p>
        {#if reason && file.fail_detail}
          <p class="font-mono text-[10px] text-[var(--text-muted)] break-all select-text">{file.fail_detail}</p>
        {/if}
      </div>
    {/if}
    <InspectorGroup title={ContractCopy.filesOnThisDevice}>
      <KeyValueRow label={ContractCopy.filesSize} value={formatSize(file.file_size)} />
      <KeyValueRow label={ContractCopy.filesModified} value={formatDateTime(file.last_modified)} />
    </InspectorGroup>
    <InspectorGroup title={ContractCopy.filesOnTheRelay}>
      {#if remote && onRelay}
        <KeyValueRow
          label={ContractCopy.filesContentHash}
          value={remote.remote_hash.slice(0, 8)}
          mono
          selectable
          tooltip={remote.remote_hash}
        />
        {#if synced?.label}
          <KeyValueRow label={ContractCopy.filesLastSynced} value={synced.label} tooltip={synced.tooltip} />
        {/if}
      {:else}
        <p class="text-xs text-[var(--text-muted)]">{ContractCopy.filesNotOnRelay}</p>
      {/if}
    </InspectorGroup>
    <div class="flex flex-col gap-2">
      <button type="button" class="btn btn-secondary w-full" onclick={() => revealFile(file)}>
        <Icon name="external" class="w-3 h-3" />{platformStore.revealFileLabel}
      </button>
      {#if onRelay}
        {#if confirmingDelete}
          <!-- The question, the daemon's refusal when there is one, and
               the two buttons. -->
          <div class="p-2.5 rounded-[var(--radius-sm)] bg-[var(--status-error-bg)] flex flex-col gap-2">
            <p class="text-xs font-medium text-[var(--text-primary)]">
              {deleteQuestion(basename(ref.path), devicesStore.deviceCount(ref.folderId))}
            </p>
            {#if deleteError}
              <InlineError message={deleteError} />
            {/if}
            <div class="flex gap-2">
              <button type="button" class="btn btn-danger" disabled={deleteBusy} onclick={() => void confirmDelete()}>
                {ContractCopy.folderPageConfirm}
              </button>
              <button type="button" class="btn btn-ghost" onclick={cancelDelete}>{ContractCopy.folderPageCancel}</button>
            </div>
          </div>
        {:else}
          <button type="button" class="btn btn-danger w-full" disabled={deleteBusy} onclick={() => (confirmingDelete = true)}>
            <Icon name="trash" class="w-3 h-3" />{ContractCopy.filesDelete}
          </button>
        {/if}
      {/if}
    </div>
  </div>
{/if}
