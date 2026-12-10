<script lang="ts">
  import { formatSize } from '../utils/format'
  import type { StorageSegment } from './storage.ts'

  // The storage bar: each segment's share of `total` in its colour, the rest
  // of the track empty. A legend near it (`StorageLegend`) names the
  // segments where the page has room; the bar itself reads as one sentence
  // to a screen reader.
  interface Props {
    segments: StorageSegment[]
    /** What the full bar stands for: the plan's storage on Home, everything the account stores on a folder's. */
    total: number
    label: string
  }

  let { segments, total, label }: Props = $props()

  function share(bytes: number): number {
    return total > 0 ? Math.min(100, (bytes / total) * 100) : 0
  }
</script>

<div
  class="h-2.5 w-full flex overflow-hidden rounded-full bg-[var(--surface-hover)]"
  role="img"
  aria-label={label}
>
  {#each segments as segment (segment.key)}
    <span
      class="h-full shrink-0 border-r border-[var(--bg-secondary)] last:border-r-0"
      style:width="{share(segment.bytes)}%"
      style:background={segment.color}
      title="{segment.label}: {formatSize(segment.bytes)}"
    ></span>
  {/each}
</div>
