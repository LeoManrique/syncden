<script lang="ts">
  import { onMount } from 'svelte'
  import DeviceRow from '../lib/components/DeviceRow.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import KeyValueRow from '@syncden/ui/components/KeyValueRow.svelte'
  import ListCard from '@syncden/ui/components/ListCard.svelte'
  import ProgressBar from '@syncden/ui/components/ProgressBar.svelte'
  import SectionHeader from '@syncden/ui/components/SectionHeader.svelte'
  import { client } from '../lib/api/client'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { fileSizeLimitLabel } from '../lib/config/statusConfig'
  import { logWarn } from '../lib/log'
  import { billingStore } from '../lib/stores/billing.svelte'
  import { devicesStore } from '../lib/stores/devices.svelte'
  import { pageIcon, pageTitle } from '../lib/stores/nav.svelte'
  import { relayStore } from '../lib/stores/relay.svelte'
  import { fillCopy, formatSize, planTitle, pluralize } from '@syncden/ui/utils/format'

  // The Account page: who is signed in, with Sign Out; the plan and its usage,
  // with Manage plan; and every device of the account, in two columns when
  // wide enough. A refused sign-out shows its reason under the row.
  let email = $derived(relayStore.status?.user_email ?? '')
  let me = $derived(billingStore.me)

  // The devices card keeps the devices poll running while it shows.
  // Until the list holds this device the relay hasn't answered.
  let devicesKnown = $derived(devicesStore.devices.some((device) => device.this_device))
  onMount(() => {
    devicesStore.watch()
    return () => devicesStore.unwatch()
  })

  function manageDevices() {
    client.openWebDashboard('devices').catch((err) => logWarn('account.manageDevices', err))
  }

  function managePlan() {
    client.openWebDashboard('plan').catch((err) => logWarn('account.managePlan', err))
  }

</script>

<SectionHeader icon={pageIcon('account')} title={pageTitle('account')} subtitle={ContractCopy.shellAccountSubtitle} />

<div class="card p-4 space-y-2.5">
  <div class="flex items-center gap-3.5">
    <Icon name="account" class="w-9 h-9 shrink-0 text-[var(--text-muted)]" />
    <div class="min-w-0 flex-1 flex flex-col gap-[3px]">
      <span class="text-[13px] font-medium text-[var(--text-primary)] truncate select-text" title={email}>{email}</span>
      <span class="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
        <Icon name="google" class="w-[11px] h-[11px]" />
        {ContractCopy.shellSignedInWithGoogle}
      </span>
    </div>
    <button
      type="button"
      onclick={() => void relayStore.signOut()}
      disabled={relayStore.signingOut}
      class="btn btn-danger shrink-0"
    >
      <Icon name="logout" class="w-3 h-3" />
      {ContractCopy.accountSignOut}
    </button>
  </div>
  {#if relayStore.signOutError}
    <InlineError message={relayStore.signOutError} />
  {/if}
</div>

<div class="flex flex-wrap items-start gap-4">
  <div class="flex-1" style:min-width="{ContractLayout.optionsColumnMinWidth}px">{@render planCard()}</div>
  <div class="flex-1" style:min-width="{ContractLayout.optionsColumnMinWidth}px">{@render devicesCard()}</div>
</div>

<!-- The plan, its storage and device meters, its largest file, and Manage
     plan, which opens the web dashboard's Plan & billing page. Before the
     first read lands it says it is loading, or why the read failed. -->
{#snippet planCard()}
  <section class="card p-4 flex flex-col gap-2.5">
    <SectionHeader icon="card" title={ContractCopy.accountPlanTitle} subtitle={ContractCopy.accountPlanSubtitle} flush>
      {#if me}
        <div class="flex items-center gap-1.5">
          {#if me.subscription_status && me.subscription_status !== 'active'}
            <span class="badge badge-warning">{me.subscription_status}</span>
          {/if}
          <span class="badge {billingStore.isPaid ? 'badge-success' : 'badge-neutral'}">{me.plan_id}</span>
        </div>
      {/if}
    </SectionHeader>
    {#if me}
      <div class="flex items-baseline gap-2">
        <span class="text-[21px] font-semibold text-[var(--text-primary)]">{planTitle(me.plan_name, me.plan_id)}</span>
        {#if billingStore.trialDaysLeft !== null}
          <span class="text-xs text-[var(--status-warning)]">
            {fillCopy(ContractCopy.accountTrialEnds, { days: pluralize(billingStore.trialDaysLeft, 'day') })}
          </span>
        {/if}
      </div>
      {@render usageMeter(
        ContractCopy.accountStorage,
        formatSize(me.storage_bytes_used),
        formatSize(me.storage_bytes_quota),
        billingStore.storagePercent,
        billingStore.storageWarning,
      )}
      {@render usageMeter(
        ContractCopy.accountDevices,
        String(me.devices_used),
        String(me.devices_quota),
        billingStore.devicesPercent,
        false,
      )}
      <!-- The largest file the account may upload, as the relay enforces
           it: a plain line, since nothing fills it up. -->
      <KeyValueRow
        label={ContractCopy.accountMaxFileSize}
        value={fileSizeLimitLabel(me.max_file_size) ?? ContractCopy.accountNoFileSizeLimit}
      />
      <button type="button" class="btn btn-secondary self-start" title={ContractCopy.accountManagePlanHelp} onclick={managePlan}>
        <Icon name="external" class="w-3 h-3" />
        {ContractCopy.accountManagePlan}
      </button>
    {:else if billingStore.error && !billingStore.loading}
      <div class="flex flex-col gap-1">
        <p class="text-[13px] font-medium text-[var(--status-error)]">{ContractCopy.accountPlanFailed}</p>
        <p class="text-xs text-[var(--text-muted)]">{billingStore.error}</p>
      </div>
    {:else}
      <div class="flex items-center gap-2 text-xs text-[var(--text-muted)]">
        <Icon name="sync" class="w-3 h-3 text-[var(--accent-primary)] animate-spin" />
        {ContractCopy.accountPlanLoading}
      </div>
    {/if}
  </section>
{/snippet}

<!-- A labelled usage bar: "Storage", "284.9 MB / 2 GB", then the bar. The
     figures turn the warning colour with the bar. -->
{#snippet usageMeter(title: string, used: string, quota: string, percent: number, warning: boolean)}
  <div class="flex flex-col gap-1.5">
    <div class="flex items-center justify-between text-xs">
      <span class="text-[var(--text-secondary)]">{title}</span>
      <span class="tabular-nums {warning ? 'text-[var(--status-warning)]' : 'text-[var(--text-muted)]'}">
        {fillCopy(ContractCopy.accountUsage, { used, quota })}
      </span>
    </div>
    <ProgressBar {percent} {warning} />
  </div>
{/snippet}

<!-- Every device of the account, this one first, each with the folders it
     syncs; the web dashboard removes one. -->
{#snippet devicesCard()}
  <ListCard
    icon="device"
    title={ContractCopy.accountDevices}
    subtitle={me ? fillCopy(ContractCopy.accountDevicesSubtitle, { used: me.devices_used, quota: me.devices_quota }) : undefined}
  >
    {#snippet trailing()}
      <button type="button" class="btn btn-ghost" title={ContractCopy.accountDevicesManageHelp} onclick={manageDevices}>
        <Icon name="external" class="w-3 h-3" />
        {ContractCopy.accountDevicesManage}
      </button>
    {/snippet}
    {#if devicesKnown}
      {#each devicesStore.devices as device (device.device_id)}
        <DeviceRow {device} showsFolders />
      {/each}
    {:else}
      <p class="px-4 py-3 text-xs text-[var(--text-faint)]">{ContractCopy.devicesUnknown}</p>
    {/if}
  </ListCard>
{/snippet}
