<script lang="ts">
  import { untrack } from 'svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatSize, formatTimeAgo, pluralize } from '@syncden/ui/utils/format'
  import DiagnosticCard from './DiagnosticCard.svelte'
  import FolderSelect from './FolderSelect.svelte'
  import PagedRows from './PagedRows.svelte'
  import { api, type StoredFile } from '../../../api.ts'
  import { storageClass, uploaderOf } from '../../../diagnostics.ts'
  import { PagedList } from '../../../paged-list.svelte.ts'

  // The files the relay stores for the account, largest first, in every
  // folder or one: each with its folder, who sent it and when, how many
  // devices started fetching it, and why it is kept, in the storage split's
  // words: a current file, an older version, a deleted file, or being
  // cleaned up.
  let { userId, folders }: { userId: string; folders: string[] } = $props()

  let folder = $state('')

  const list = new PagedList<string, StoredFile, string>(async (folderId, after) => {
    const answer = await api.storedFiles(userId, { folder: folderId, cursor: after })
    return { items: answer.files, next: answer.next_cursor || null }
  })

  function show(folderId: string) {
    folder = folderId
    void list.load(folderId)
  }

  // A folder that leaves the account's list is no longer offered, so the
  // card goes back to every folder.
  $effect(() => {
    if (folder && !folders.includes(folder)) untrack(() => show(''))
  })
</script>

<DiagnosticCard
  icon="file"
  title="Stored files"
  description="Every file and version the relay keeps for the account, largest first."
  onOpen={() => show(folder)}
>
  {#snippet controls()}
    <FolderSelect label="Folder" {folders} allFolders value={folder} onChange={show} />
  {/snippet}
  <PagedRows
    {list}
    what="stored files"
    retry={() => show(folder)}
    empty={{ icon: 'file', title: 'No stored files', description: 'The relay keeps no file for the account here.' }}
  >
    {#snippet row(file)}
      {@const kept = storageClass(file.class)}
      <li class="px-4 py-3 flex items-center gap-3">
        <span class="min-w-0 flex-1 flex flex-col">
          <span class="text-[13px] font-medium text-[var(--text-primary)] [overflow-wrap:anywhere]">{file.file_path}</span>
          <span class="text-[12px] text-[var(--text-muted)]">
            {file.folder_id} · sent {formatTimeAgo(file.uploaded_at, tickStore.now).label} by {uploaderOf(file)} · fetched by {pluralize(file.downloads, 'device')}
          </span>
        </span>
        <span class="shrink-0 flex flex-col items-end gap-1">
          <span class="text-[13px] tabular-nums text-[var(--text-secondary)]">{formatSize(file.file_size)}</span>
          <span class="badge {kept.badge}">{kept.label}</span>
        </span>
      </li>
    {/snippet}
  </PagedRows>
</DiagnosticCard>
