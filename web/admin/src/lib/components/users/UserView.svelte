<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { resolve } from '$app/paths'
  import ChangeRow from '@syncden/ui/account/ChangeRow.svelte'
  import DeviceRow from '@syncden/ui/account/DeviceRow.svelte'
  import { deviceName } from '@syncden/ui/account/devices.ts'
  import StorageBar from '@syncden/ui/account/StorageBar.svelte'
  import StorageLegend from '@syncden/ui/account/StorageLegend.svelte'
  import { folderTotal, storageSegments } from '@syncden/ui/account/storage.ts'
  import type { Device } from '@syncden/ui/account/types.ts'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import ListCard from '@syncden/ui/components/ListCard.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { formatSize, formatTimeAgo, pluralize } from '@syncden/ui/utils/format'
  import Avatar from '@syncden/ui/web/Avatar.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { refocusIfLost } from '@syncden/ui/web/focus.ts'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import ConfirmDialog from '../ConfirmDialog.svelte'
  import CopyValue from '../CopyValue.svelte'
  import AccountAccessCard from './AccountAccessCard.svelte'
  import OverrideDialog from './OverrideDialog.svelte'
  import UserTimeline from './UserTimeline.svelte'
  import DeliveriesCard from './diagnostics/DeliveriesCard.svelte'
  import ManifestCard from './diagnostics/ManifestCard.svelte'
  import StoredFilesCard from './diagnostics/StoredFilesCard.svelte'
  import { api, type ConsoleUser } from '../../api.ts'
  import { formatDay, formatWhen } from '../../dates.ts'
  import { sessionEnded } from '../../session.svelte.ts'
  import { billingLines, planSourceLine, statusBadge, statusLabel } from '../../users.ts'
  import { refusalOf } from '../../write-errors.ts'

  // One account's page: its plan, subscription, usage, devices, folders,
  // timeline and diagnostics, with the operator's actions on it. The console
  // never changes a subscription. The route mounts one per user id.
  let { userId }: { userId: string } = $props()

  const user = new Loader(() => api.user(userId), sessionEnded)

  let overriding = $state(false)
  let clearing = $state(false)
  let resyncing = $state(false)
  let resyncNote = $state<string | null>(null)
  let resyncError = $state<string | null>(null)
  let notice = $state('')
  let removing = $state<Device | null>(null)
  // Bumped after each change made here, so the timeline shows it.
  let changes = $state(0)

  onMount(() => {
    void user.load()
  })

  function took(answer: ConsoleUser, said: string) {
    user.set(answer)
    notice = said
    changes++
  }

  async function resync() {
    resyncing = true
    resyncNote = null
    resyncError = null
    try {
      const { changed } = await api.resync(userId)
      resyncNote = changed ? 'Updated from Stripe.' : 'Nothing to change: the relay already matched Stripe.'
      if (changed) await user.refresh()
      changes++
    } catch (err) {
      resyncError = refusalOf(err, 'read the subscription from Stripe')
    } finally {
      resyncing = false
    }
  }

  async function signedOut(devices: number) {
    notice = `Signed out everywhere: ${pluralize(devices, 'device')} removed.`
    changes++
    await user.refresh()
  }
</script>

<p class="sr-only" role="status">{notice}</p>

{#if user.failure}
  <LoadFailed
    failure={user.failure}
    what="This user"
    notFoundDescription="There is no account with this id."
    onRetry={() => void user.load()}
  >
    {#snippet notFound()}
      <a href={resolve('/users')} class="btn btn-secondary mt-4">See the users</a>
    {/snippet}
  </LoadFailed>
{:else if user.data}
  {@const u = user.data}
  {@const usage = u.usage}
  {@const segments = storageSegments(usage.folders)}
  {@const locale = navigator.language}
  {@const folderIds = u.folders.map((folder) => folder.folder_id)}
  {@const deviceNames = new Map(u.devices.map((device) => [device.device_id, deviceName(device.hostname, device.os)]))}
  <div class="flex items-center gap-4 min-w-0">
    <Avatar user={u} size={48} />
    <div class="min-w-0 flex-1">
      <PageHeader title={u.name || u.email} description={u.name ? u.email : undefined} />
    </div>
  </div>
  <p class="text-[12px] text-[var(--text-muted)]">
    Joined {formatDay(u.joined, locale)} · last active {u.last_active ? formatTimeAgo(u.last_active, tickStore.now).label : 'never'} ·
    signed in with Google <time datetime={u.last_sign_in} title={formatWhen(u.last_sign_in, locale)}>{formatTimeAgo(u.last_sign_in, tickStore.now).label}</time>
  </p>

  <section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="plan-title">
    <div class="flex flex-wrap items-center gap-2">
      <h2 id="plan-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Plan: {u.plan.name}</h2>
      {#if u.plan_source === 'override'}
        <span class="badge badge-warning">Override</span>
      {/if}
    </div>
    <p class="text-[13px] text-[var(--text-secondary)]">{planSourceLine(u, locale)}</p>
    {#if u.override}
      <p class="text-[13px] text-[var(--text-secondary)] [overflow-wrap:anywhere]">
        <span class="text-[var(--text-muted)]">Reason:</span> {u.override.reason}
      </p>
      {#if u.plan_source !== 'override'}
        <p class="text-[12px] text-[var(--text-muted)]">This override has ended; it is cleared within the hour.</p>
      {/if}
    {/if}
    <div class="flex flex-wrap gap-2">
      <button type="button" class="btn btn-secondary" onclick={() => (overriding = true)}>
        {u.override ? 'Change override…' : 'Override plan…'}
      </button>
      {#if u.override}
        <button type="button" class="btn btn-ghost" onclick={() => (clearing = true)}>Clear override</button>
      {/if}
    </div>
  </section>

  <section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="billing-title">
    <div class="flex flex-wrap items-center gap-2">
      <h2 id="billing-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Subscription</h2>
      <span class="badge {statusBadge(u.billing.status)}">{statusLabel(u.billing.status)}</span>
      {#if u.billing.mode}
        <span class="text-[12px] text-[var(--text-muted)]">Stripe {u.billing.mode} mode</span>
      {/if}
    </div>
    {#if u.billing.status}
      <p class="text-[13px] text-[var(--text-secondary)]">
        {u.subscription_plan.name} · {billingLines(u, locale).join(' · ')}
      </p>
    {:else}
      <p class="text-[13px] text-[var(--text-secondary)]">
        Never subscribed{u.billing.has_used_trial ? ', trial used' : ''}.
      </p>
    {/if}
    {#if !u.billing.mode}
      <p class="text-[12px] text-[var(--text-muted)]">Billing is off on this relay.</p>
    {/if}
    <div class="flex flex-wrap items-center gap-2">
      {#if u.billing.customer_url}
        <a href={u.billing.customer_url} target="_blank" rel="noreferrer" class="btn btn-secondary">
          Customer in Stripe
          <Icon name="external" class="w-3.5 h-3.5" />
        </a>
      {/if}
      {#if u.billing.subscription_url}
        <a href={u.billing.subscription_url} target="_blank" rel="noreferrer" class="btn btn-secondary">
          Subscription in Stripe
          <Icon name="external" class="w-3.5 h-3.5" />
        </a>
      {/if}
      {#if u.billing.mode && u.billing.subscription_id}
        <button type="button" class="btn btn-ghost" disabled={resyncing} onclick={() => void resync()}>
          {resyncing ? 'Reading Stripe…' : 'Re-sync from Stripe'}
        </button>
      {/if}
    </div>
    {#if resyncNote}
      <p class="text-[12px] text-[var(--text-secondary)]" role="status">{resyncNote}</p>
    {/if}
    {#if resyncError}
      <InlineError message={resyncError} />
    {/if}
    <p class="text-[12px] text-[var(--text-muted)]">Subscriptions change in Stripe and reach the relay by webhook.</p>
  </section>

  <section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="usage-title">
    <h2 id="usage-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Usage</h2>
    <p class="text-[13px] text-[var(--text-secondary)] tabular-nums">
      <span class="text-[var(--text-primary)] font-semibold">{formatSize(usage.used_bytes)} of {formatSize(usage.storage_bytes)}</span>
      · {usage.devices} of {pluralize(usage.max_devices, 'device')} · {usage.max_file_size > 0
        ? `${formatSize(usage.max_file_size)} per file`
        : 'any file size'}
    </p>
    <StorageBar
      {segments}
      total={Math.max(usage.storage_bytes, usage.used_bytes)}
      label="{formatSize(usage.used_bytes)} of {formatSize(usage.storage_bytes)} used"
    />
    {#if segments.length > 0}
      <StorageLegend {segments} />
    {:else}
      <p class="text-[12px] text-[var(--text-muted)]">Nothing is stored yet.</p>
    {/if}
  </section>

  <ListCard icon="device" title="Devices" subtitle={pluralize(u.devices.length, 'device')}>
    {#each u.devices as device (device.device_id)}
      <DeviceRow {device} showAddress showFolders>
        {#snippet trailing()}
          <button type="button" class="btn btn-secondary shrink-0" onclick={() => (removing = device)}>Remove…</button>
        {/snippet}
      </DeviceRow>
    {:else}
      <EmptyState icon="device" title="No devices" description="The account has no device signed in." />
    {/each}
  </ListCard>

  <ListCard icon="folder" title="Folders" subtitle={pluralize(u.folders.length, 'folder')}>
    {#each u.folders as folder (folder.folder_id)}
      <div class="px-4 py-3 flex items-center gap-3">
        <Icon name="folder" class="w-4 h-4 shrink-0 text-[var(--text-secondary)]" />
        <span class="min-w-0 flex-1 flex flex-col">
          <span class="truncate text-[13px] font-medium text-[var(--text-primary)]">{folder.folder_id}</span>
          <span class="text-[12px] text-[var(--text-muted)]">
            {pluralize(folder.files, 'file')} · {folder.last_change_at
              ? `changed ${formatTimeAgo(folder.last_change_at, tickStore.now).label}`
              : 'no changes yet'}{folder.deletes_at
              ? ` · no device syncs it, deleted ${formatDay(folder.deletes_at, locale)}`
              : ''}
          </span>
        </span>
        <span class="shrink-0 text-[13px] tabular-nums text-[var(--text-secondary)]">{formatSize(folderTotal(folder))}</span>
      </div>
    {:else}
      <EmptyState icon="folder" title="No folders" description="The account syncs no folder yet." />
    {/each}
  </ListCard>

  <ListCard icon="history" title="Recent changes">
    {#each u.recent_changes as change (`${change.folder_id}/${change.identity_id}`)}
      <ChangeRow {change} />
    {:else}
      <EmptyState icon="history" title="No changes yet" description="Files the account’s devices change show here." />
    {/each}
  </ListCard>

  <UserTimeline {userId} version={changes} />

  <div class="flex flex-col gap-1 pt-2">
    <h2 class="text-[15px] font-semibold text-[var(--text-primary)]">Diagnostics</h2>
    <p class="text-[12px] text-[var(--text-muted)]">Each opens on demand. Every page you read is recorded in the audit log, since it shows the account’s file names.</p>
  </div>
  <StoredFilesCard {userId} folders={folderIds} />
  <DeliveriesCard {userId} />
  <ManifestCard {userId} folders={folderIds} {deviceNames} />

  <AccountAccessCard user={u} onSignedOut={(devices) => void signedOut(devices)} />

  <section class="card p-4 flex flex-col gap-3" aria-label="Details">
    <dl class="flex flex-col gap-1">
      <CopyValue label="User id" value={u.id} />
      {#if u.billing.customer_id}
        <CopyValue label="Customer" value={u.billing.customer_id} />
      {/if}
      {#if u.billing.subscription_id}
        <CopyValue label="Subscription" value={u.billing.subscription_id} />
      {/if}
    </dl>
  </section>

  {#if overriding}
    <OverrideDialog user={u} onClose={() => (overriding = false)} onSaved={(answer) => took(answer, 'The override was saved.')} />
  {/if}

  {#if removing}
    {@const device = removing}
    <ConfirmDialog
      title="Remove this device?"
      subtitle={deviceName(device.hostname, device.os)}
      confirmLabel="Remove device"
      busyLabel="Removing…"
      doing="remove the device"
      danger
      change={() => recentSignIn.run(() => api.removeDevice(userId, device.device_id))}
      onDone={(answer) => took(answer, 'The device was removed.')}
      onClose={() => {
        removing = null
        // Its Remove went with the device, so focus goes to the heading.
        void tick().then(refocusIfLost)
      }}
    >
      <p class="text-[13px] text-[var(--text-secondary)]">
        The device is signed out the next time it connects and stays out until the account signs it in again. Its files
        stay on it. Syncden keeps the folders no other device syncs for 7 days, then deletes its copy of them.
      </p>
    </ConfirmDialog>
  {/if}

  {#if clearing}
    <ConfirmDialog
      title="Clear the override?"
      subtitle={u.email}
      confirmLabel="Clear override"
      busyLabel="Clearing…"
      doing="clear the override"
      change={() => api.clearOverride(userId)}
      onDone={(answer) => took(answer, 'The override was cleared.')}
      onClose={() => {
        clearing = false
        // Clear override went with the override, so focus goes to the heading.
        void tick().then(refocusIfLost)
      }}
    >
      <p class="text-[13px] text-[var(--text-secondary)]">
        The account goes back to the plan its subscription gives: {u.subscription_plan.name}.
      </p>
    </ConfirmDialog>
  {/if}
{:else}
  <LoadingCard />
{/if}
