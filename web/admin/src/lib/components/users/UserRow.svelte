<script lang="ts">
  import { resolve } from '$app/paths'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatSize, formatTimeAgo, pluralize } from '@syncden/ui/utils/format'
  import Avatar from '@syncden/ui/web/Avatar.svelte'
  import type { UserRow } from '../../api.ts'
  import { formatDay } from '../../dates.ts'
  import { statusBadge, statusLabel } from '../../users.ts'

  // One account of the user list, linking to its page: who it is, its plan
  // (marked when an override gives it) and subscription, its storage against
  // the plan, its devices, when a device was last seen and when it joined.
  let { user }: { user: UserRow } = $props()

  let lastActive = $derived(user.last_active ? formatTimeAgo(user.last_active, tickStore.now).label : 'No device yet')
</script>

<li>
  <a
    href={resolve('/users/[id]', { id: user.id })}
    class="px-4 py-3 flex items-center gap-3 hover:bg-[var(--surface-hover)] focus-visible:outline-2 focus-visible:outline-[var(--accent-primary)] focus-visible:-outline-offset-2"
  >
    <Avatar {user} size={32} />
    <span class="min-w-0 flex-1 flex flex-col gap-0.5">
      <span class="truncate text-[13px] font-medium text-[var(--text-primary)]">{user.email}</span>
      <span class="truncate text-[12px] text-[var(--text-muted)]">
        {user.name || 'No name'} · joined {formatDay(user.joined, navigator.language)}
      </span>
      <span class="flex flex-wrap items-center gap-1.5 text-[12px] text-[var(--text-secondary)]">
        <span>{user.plan.name}</span>
        {#if user.overridden}
          <span class="badge badge-warning">Override</span>
        {/if}
        <span class="badge {statusBadge(user.status)}">{statusLabel(user.status)}</span>
      </span>
    </span>
    <span class="shrink-0 flex flex-col items-end gap-0.5 text-[12px] tabular-nums text-[var(--text-muted)] text-right">
      <span>{formatSize(user.used_bytes)} of {formatSize(user.storage_bytes)}</span>
      <span>{pluralize(user.devices, 'device')}</span>
      <span>{lastActive}</span>
    </span>
  </a>
</li>
