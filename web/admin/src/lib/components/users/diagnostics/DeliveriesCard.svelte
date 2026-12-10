<script lang="ts">
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatSize, formatTimeAgo } from '@syncden/ui/utils/format'
  import DiagnosticCard from './DiagnosticCard.svelte'
  import PagedRows from './PagedRows.svelte'
  import { api, type Delivery } from '../../../api.ts'
  import { formatWhen } from '../../../dates.ts'
  import { deviceLabel } from '../../../diagnostics.ts'
  import { PagedList } from '../../../paged-list.svelte.ts'

  // Which of the account's devices started fetching which file, newest
  // first: a row is written on a device's first request for a file, so it
  // says the fetch started, not that it ended.
  let { userId }: { userId: string } = $props()

  const list = new PagedList<null, Delivery>(async (_, before) => {
    const answer = await api.deliveries(userId, before)
    return { items: answer.deliveries, next: answer.next_before || null }
  })
</script>

<DiagnosticCard
  icon="download"
  title="Deliveries"
  description="Which device started fetching which file, and when, newest first."
  onOpen={() => void list.load(null)}
>
  <PagedRows
    {list}
    what="deliveries"
    retry={() => void list.load(null)}
    empty={{ icon: 'download', title: 'No deliveries', description: 'No device of the account has fetched a file yet.' }}
  >
    {#snippet row(delivery)}
      <li class="px-4 py-3 flex items-center gap-3">
        <span class="min-w-0 flex-1 flex flex-col">
          <span class="text-[13px] font-medium text-[var(--text-primary)] [overflow-wrap:anywhere]">{delivery.file_path}</span>
          <span class="text-[12px] text-[var(--text-muted)]">
            {delivery.folder_id} · to {deviceLabel(delivery.hostname, delivery.device_id)} ·
            <time datetime={delivery.at} title={formatWhen(delivery.at, navigator.language)}>{formatTimeAgo(delivery.at, tickStore.now).label}</time>
          </span>
        </span>
        <span class="shrink-0 text-[13px] tabular-nums text-[var(--text-secondary)]">{formatSize(delivery.file_size)}</span>
      </li>
    {/snippet}
  </PagedRows>
</DiagnosticCard>
