<script lang="ts">
  import Icon from '../components/Icon.svelte'
  import MiddleText from '../components/MiddleText.svelte'
  import { tickStore } from '../stores/tick.svelte.ts'
  import { formatTimeAgo } from '../utils/format'
  import type { RecentChange } from './types.ts'
  import { summarize } from './changes.ts'

  // One recent change: its mark, the name, what happened by which device and
  // where, and when. On its folder's page (`inFolder`) the place is the path
  // inside the folder.
  interface Props {
    change: RecentChange
    inFolder?: boolean
  }

  let { change, inFolder = false }: Props = $props()

  let summary = $derived(summarize(change, inFolder))
  let ago = $derived(formatTimeAgo(change.at, tickStore.now))
</script>

<div class="px-4 py-2.5 flex items-center gap-3">
  <span
    class="w-8 h-8 shrink-0 rounded-[var(--radius-sm)] flex items-center justify-center"
    style:background={summary.background}
    style:color={summary.color}
  >
    <Icon name={change.is_dir ? 'folder' : summary.icon} class="w-4 h-4" />
  </span>
  <div class="min-w-0 flex-1 flex flex-col">
    <MiddleText text={summary.name} class="text-[13px] font-medium text-[var(--text-primary)]" />
    <span class="text-[12px] text-[var(--text-muted)] break-words">
      {summary.what}{summary.by ? ` on ${summary.by}` : ''}{summary.where ? ` · ${summary.where}` : ''}
    </span>
  </div>
  <time datetime={change.at} title={ago.tooltip} class="shrink-0 text-[12px] tabular-nums text-[var(--text-muted)]">{ago.label}</time>
</div>
