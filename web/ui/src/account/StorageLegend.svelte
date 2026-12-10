<script lang="ts">
  import { formatSize } from '../utils/format'
  import type { StorageSegment } from './storage.ts'

  // A storage bar's legend: each segment's colour, its name and its size. A
  // folder's name links to its page when the app has one (`folderHref`).
  interface Props {
    segments: StorageSegment[]
    folderHref?: (folderId: string) => string
  }

  let { segments, folderHref }: Props = $props()
</script>

<ul class="grid grid-cols-2 phone:grid-cols-1 gap-x-6 gap-y-1.5 pt-1">
  {#each segments as segment (segment.key)}
    <li class="min-w-0 flex items-center gap-2 text-[12px]">
      <span class="w-2 h-2 shrink-0 rounded-full" style:background={segment.color}></span>
      {#if segment.folderId && folderHref}
        <a
          href={folderHref(segment.folderId)}
          class="min-w-0 truncate text-[var(--text-secondary)] hover:text-[var(--accent-primary)] hover:underline"
        >
          {segment.label}
        </a>
      {:else}
        <span class="min-w-0 truncate text-[var(--text-secondary)]">{segment.label}</span>
      {/if}
      <span class="ml-auto shrink-0 tabular-nums text-[var(--text-muted)]">{formatSize(segment.bytes)}</span>
    </li>
  {/each}
</ul>
