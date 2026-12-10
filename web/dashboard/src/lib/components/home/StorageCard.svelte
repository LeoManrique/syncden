<script lang="ts">
  import { resolve } from '$app/paths'
  import { formatSize, planTitle } from '@syncden/ui/utils/format'
  import StorageBar from '@syncden/ui/account/StorageBar.svelte'
  import StorageLegend from '@syncden/ui/account/StorageLegend.svelte'
  import type { Home } from '../../api.ts'
  import { storagePercent } from '../../health.ts'
  import { storageSegments } from '@syncden/ui/account/storage.ts'

  // Home's storage: how much of the plan is used, a bar split by folder and
  // by what is kept besides the current files, a legend that names each part
  // (a folder's links to it), and Manage plan.
  let { home }: { home: Home } = $props()

  let used = $derived(home.storage.used_bytes)
  let quota = $derived(home.plan.storage_bytes)
  let segments = $derived(storageSegments(home.storage.folders))
  let summary = $derived(`${formatSize(used)} of ${formatSize(quota)} used`)
</script>

<section class="card p-5 phone:p-4 flex flex-col gap-3">
  <div class="flex items-center justify-between gap-3">
    <h2 class="text-[15px] font-semibold text-[var(--text-primary)]">Storage</h2>
    <a href={resolve('/plan')} class="text-[13px] text-[var(--accent-primary)] hover:underline">Manage plan</a>
  </div>
  <p class="text-[13px] text-[var(--text-secondary)]">
    <span class="text-[var(--text-primary)] font-semibold tabular-nums">{summary}</span>
    <span class="text-[var(--text-muted)]"> · {storagePercent(home)}% of the {planTitle(home.plan.name, home.plan.id)} plan</span>
  </p>
  <StorageBar {segments} total={Math.max(quota, used)} label={summary} />
  {#if segments.length > 0}
    <StorageLegend {segments} folderHref={(id) => resolve('/folders/[id]', { id })} />
  {:else}
    <p class="text-[12px] text-[var(--text-muted)]">Nothing is stored yet.</p>
  {/if}
</section>
