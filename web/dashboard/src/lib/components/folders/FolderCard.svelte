<script lang="ts">
  import { resolve } from '$app/paths'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatSize } from '@syncden/ui/utils/format'
  import StorageBar from '@syncden/ui/account/StorageBar.svelte'
  import type { Device, FolderSummary } from '../../api.ts'
  import { folderFacts, syncedByLine } from '../../folders.ts'
  import { folderSegments, folderTotal, shareOf } from '@syncden/ui/account/storage.ts'

  // One folder on the Folders page, linking to its page: its id, what it
  // stores as a bar against everything the account stores, its facts and
  // the devices that sync it, or when Syncden deletes it when none does.
  interface Props {
    folder: FolderSummary
    /** What the account stores, which the bar stands for. */
    usedBytes: number
    devices: Device[]
  }

  let { folder, usedBytes, devices }: Props = $props()

  let total = $derived(folderTotal(folder))
  let facts = $derived(folderFacts(folder, usedBytes, tickStore.now))
</script>

<a
  href={resolve('/folders/[id]', { id: folder.folder_id })}
  class="card p-4 flex flex-col gap-3 hover:border-[var(--surface-border-strong)] focus-visible:outline-2 focus-visible:outline-[var(--accent-primary)]"
>
  <div class="flex items-center gap-3">
    <span class="w-8 h-8 shrink-0 rounded-[var(--radius-sm)] flex items-center justify-center bg-[var(--surface-hover)] text-[var(--text-secondary)]">
      <Icon name="folder" class="w-4 h-4" />
    </span>
    <span class="min-w-0 flex-1 truncate text-[14px] font-semibold text-[var(--text-primary)]">{folder.folder_id}</span>
    <span class="shrink-0 text-[13px] tabular-nums text-[var(--text-secondary)]">{formatSize(total)}</span>
    <Icon name="chevron-right" class="w-3.5 h-3.5 shrink-0 text-[var(--text-muted)]" />
  </div>
  <StorageBar segments={folderSegments(folder)} total={usedBytes} label="{formatSize(total)}, {shareOf(total, usedBytes)}% of your storage" />
  <div class="flex flex-col gap-0.5 text-[12px] text-[var(--text-muted)]">
    <span class="break-words">{facts.join(' · ')}</span>
    <span class="break-words">{syncedByLine(devices, folder.deletes_at, navigator.language)}</span>
  </div>
</a>
