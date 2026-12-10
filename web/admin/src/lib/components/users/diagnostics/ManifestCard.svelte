<script lang="ts">
  import { untrack } from 'svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatSize, formatTimeAgo } from '@syncden/ui/utils/format'
  import DiagnosticCard from './DiagnosticCard.svelte'
  import FolderSelect from './FolderSelect.svelte'
  import PagedRows from './PagedRows.svelte'
  import { api, type ManifestEntry } from '../../../api.ts'
  import { manifestKind } from '../../../diagnostics.ts'
  import { PagedList } from '../../../paged-list.svelte.ts'

  // One of the account's folders as the apps read it from the relay, by path,
  // deleted entries included. The search runs on Find, since every page read
  // is recorded. A device missing from `deviceNames` shows its id.
  interface Props {
    userId: string
    folders: string[]
    deviceNames: Map<string, string>
  }

  let { userId, folders, deviceNames }: Props = $props()

  interface Query {
    folderId: string
    path: string
  }

  let shown = $state<Query>({ folderId: '', path: '' })
  let typed = $state('')

  const list = new PagedList<Query, ManifestEntry, string>(async (query, after) => {
    const answer = await api.manifest(userId, query, after)
    return { items: answer.files, next: answer.next_cursor || null }
  })

  function show(query: Query) {
    shown = query
    if (query.folderId) void list.load(query)
  }

  function find(event: SubmitEvent) {
    event.preventDefault()
    show({ ...shown, path: typed.trim() })
  }

  // A folder that leaves the account's list is no longer offered, so the
  // card moves to the first folder left, as opening it does.
  $effect(() => {
    if (shown.folderId && !folders.includes(shown.folderId)) {
      untrack(() => {
        typed = ''
        show({ folderId: folders[0] ?? '', path: '' })
      })
    }
  })
</script>

<DiagnosticCard
  icon="folder-open"
  title="Folder manifest"
  description="A folder as the apps read it, deleted files included, by path."
  onOpen={() => show({ folderId: folders[0] ?? '', path: '' })}
>
  {#snippet controls()}
    {#if folders.length > 0}
      <FolderSelect label="Folder" {folders} value={shown.folderId} onChange={(folderId) => show({ ...shown, folderId })} />
    {/if}
  {/snippet}
  {#if folders.length === 0}
    <EmptyState icon="folder" title="No folders" description="The account syncs no folder yet." />
  {:else}
    <form class="px-4 py-3 border-b border-[var(--surface-border)] flex gap-2" role="search" onsubmit={find}>
      <input class="input flex-1 min-w-0" type="search" placeholder="Path holds…" aria-label="Path holds" bind:value={typed} />
      <button type="submit" class="btn btn-secondary">Find</button>
    </form>
    <PagedRows
      {list}
      what="manifest rows"
      retry={() => show(shown)}
      empty={shown.path
        ? { icon: 'search', title: 'No path matches', description: `No path in this folder holds “${shown.path}”.` }
        : { icon: 'folder', title: 'Nothing in this folder', description: 'The relay holds no file or folder here.' }}
    >
      {#snippet row(entry)}
        {@const kind = manifestKind(entry)}
        <li class="px-4 py-3 flex items-center gap-3">
          <span class="min-w-0 flex-1 flex flex-col">
            <span class="text-[13px] font-medium text-[var(--text-primary)] [overflow-wrap:anywhere]">{entry.file_path}</span>
            <span class="text-[12px] text-[var(--text-muted)] [overflow-wrap:anywhere]">
              change {entry.change_seq} by {deviceNames.get(entry.updated_by_device) ?? entry.updated_by_device} · modified {formatTimeAgo(entry.last_modified, tickStore.now).label}
            </span>
          </span>
          <span class="shrink-0 flex flex-col items-end gap-1">
            {#if !entry.is_dir}
              <span class="text-[13px] tabular-nums text-[var(--text-secondary)]">{formatSize(entry.file_size)}</span>
            {/if}
            {#if kind}
              <span class="badge {kind.badge}">{kind.label}</span>
            {/if}
          </span>
        </li>
      {/snippet}
    </PagedRows>
  {/if}
</DiagnosticCard>
