<script lang="ts">
  import { onDestroy, onMount } from 'svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import InstallCommand from '../lib/components/InstallCommand.svelte'
  import KeyValueRow from '@syncden/ui/components/KeyValueRow.svelte'
  import PatternEditor from '../lib/components/PatternEditor.svelte'
  import SectionHeader from '@syncden/ui/components/SectionHeader.svelte'
  import Toggle from '@syncden/ui/components/Toggle.svelte'
  import ToneMark from '@syncden/ui/components/ToneMark.svelte'
  import type { IconName } from '@syncden/ui/components/icons'
  import { themeStore, type Theme } from '../lib/stores/theme.svelte'
  import { configStore, mutationCopy, mutationTarget } from '../lib/stores/config.svelte'
  import { devicesStore } from '../lib/stores/devices.svelte'
  import { platformStore } from '../lib/stores/platform.svelte'
  import { relayStore } from '../lib/stores/relay.svelte'
  import { updateStore } from '../lib/stores/update.svelte'
  import { versionStore } from '../lib/stores/version.svelte'
  import { client, userDetail } from '../lib/api/client'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { pageIcon, pageTitle } from '../lib/stores/nav.svelte'
  import { connectionPill, relayErrorHeadline, relayOfflineBody } from '../lib/config/statusConfig'
  import { fillCopy, formatDateTime, formatTime } from '@syncden/ui/utils/format'
  import { logError, logWarn } from '../lib/log'

  // The Settings page: General (appearance and start at login) and the global
  // ignore patterns on the left, the connection and About on the right, one
  // column when the page is narrow.

  const gap = 16

  const themes: { id: Theme; label: string }[] = [
    { id: 'dark', label: ContractCopy.settingsThemeDark },
    { id: 'light', label: ContractCopy.settingsThemeLight },
    { id: 'teal', label: ContractCopy.settingsThemeTeal },
  ]

  let subtitle = $derived(
    platformStore.settingsShortcut
      ? `${ContractCopy.shellSettingsSubtitle} · ${platformStore.settingsShortcut}`
      : ContractCopy.shellSettingsSubtitle,
  )

  // Launch at login, owned by the daemon (`GET`/`PATCH /api/autostart`).
  // `null` means unknown (no read has landed, or it failed): the switch is
  // disabled with the reason under it.
  let autostart = $state<boolean | null>(null)
  let autostartBusy = $state(false)
  let autostartError = $state<string | null>(null)
  // Whether a read has completed since the page opened: the "couldn't read"
  // copy is earned by a read that failed, never shown ahead of the first one.
  let autostartRead = $state(false)
  // Stamps each read so an older answer never lands over a newer one (a
  // failed write re-reads while the first read may still be out).
  let readEpoch = 0

  // The page only shows while the daemon is ready, so every visit reads.
  onMount(() => {
    void readAutostart()
  })

  async function readAutostart() {
    const epoch = ++readEpoch
    let value: boolean | null = null
    try {
      value = await client.isAutostartEnabled()
    } catch (err) {
      logWarn('settings.autostart', err)
    }
    if (epoch !== readEpoch) return
    autostart = value
    autostartRead = true
  }

  async function toggleAutostart() {
    if (autostartBusy || autostart === null) return
    const next = !autostart
    autostart = next
    autostartBusy = true
    autostartError = null
    try {
      await client.setAutostartEnabled(next)
    } catch (err) {
      // The daemon stores the preference before the OS step that can fail, so
      // re-read it rather than revert, and show the error under the row.
      logError('settings.setAutostart', err)
      autostartError = mutationCopy.failed(mutationCopy.autostart, userDetail(err))
      await readAutostart()
    } finally {
      autostartBusy = false
    }
  }

  // The plain description, or why the switch is unknown once a read has
  // failed (while the first read is still out it stays the description).
  let autostartHint = $derived(
    autostart === null && autostartRead ? ContractCopy.settingsAutostartUnreadable : ContractCopy.settingsAutostartHint,
  )

  let globalBusy = $derived(configStore.isBusy(mutationTarget.globalPatterns))
  let globalError = $derived(configStore.mutationErrors[mutationTarget.globalPatterns] ?? null)
  // Leaving the page drops the editor's draft, so its message goes too.
  onDestroy(() => configStore.dismissMutationError(mutationTarget.globalPatterns))

  let status = $derived(relayStore.status)
  let pill = $derived(connectionPill(status))
  let deviceName = $derived(devicesStore.thisDevice?.hostname)

  // A refused open is logged, not shown.
  function showLogs() {
    client.showLogs().catch((err) => logWarn('settings.showLogs', err))
  }

  function openConfigFile() {
    client.openConfigFile().catch((err) => logWarn('settings.openConfigFile', err))
  }
</script>

<!-- Appearance and Start at login. -->
{#snippet generalCard()}
  <section class="card p-4 flex flex-col gap-2.5">
    <SectionHeader icon="settings" title={ContractCopy.settingsGeneralTitle} flush />
    <div class="flex items-center justify-between gap-4">
      <span id="appearance-label" class="text-[13px] text-[var(--text-primary)]">{ContractCopy.settingsAppearance}</span>
      <div
        role="radiogroup"
        aria-labelledby="appearance-label"
        class="inline-flex gap-0.5 p-0.5 rounded-[8px] bg-[var(--bg-primary)] border border-[var(--surface-border)]"
      >
        {#each themes as t (t.id)}
          {@const selected = themeStore.current === t.id}
          <button
            type="button"
            role="radio"
            aria-checked={selected}
            onclick={() => themeStore.set(t.id)}
            class="px-2.5 py-[3px] text-xs rounded-sm transition-colors
              {selected
                ? 'bg-[var(--bg-elevated)] text-[var(--text-primary)] font-medium shadow-sm'
                : 'text-[var(--text-muted)] hover:text-[var(--text-primary)]'}"
          >
            {t.label}
          </button>
        {/each}
      </div>
    </div>

    <div class="border-t border-[var(--surface-border)]"></div>

    <div class="flex flex-col gap-1.5">
      <div class="flex items-center justify-between gap-4">
        <div class="flex flex-col gap-0.5">
          <span class="text-[13px] text-[var(--text-primary)]">{ContractCopy.settingsAutostart}</span>
          <span id="autostart-hint" class="text-[11px] text-[var(--text-muted)]">{autostartHint}</span>
        </div>
        <Toggle
          active={autostart === true}
          onToggle={toggleAutostart}
          disabled={autostart === null || autostartBusy}
          title={ContractCopy.settingsAutostart}
          describedBy="autostart-hint"
        />
      </div>
      {#if autostartError}
        <InlineError message={autostartError} />
      {/if}
    </div>
    <p class="text-[11px] text-[var(--text-faint)]">{ContractCopy.settingsBackgroundNote}</p>
  </section>
{/snippet}

<!-- The patterns every folder ignores, on every device of the account, saved
     whole. A save is not optimistic: the list re-renders from the daemon's
     config, and a failure shows under the editor. -->
{#snippet ignoreCard()}
  <section class="card p-4 flex flex-col gap-2.5">
    <SectionHeader icon="forbid" title={ContractCopy.settingsIgnoreTitle} subtitle={ContractCopy.settingsIgnoreSubtitle} flush />
    <PatternEditor
      patterns={configStore.config?.global_ignore ?? []}
      busy={globalBusy}
      onSave={(rules) => configStore.saveGlobalPatterns(rules.patterns)}
    />
    {#if globalError}
      <InlineError message={globalError} />
    {/if}
    <p class="text-[11px] text-[var(--text-faint)]">{ContractCopy.settingsIgnoreFolderNote}</p>
  </section>
{/snippet}

<!-- The relay's status in a word, the reason it is offline or refused, its
     address and this device's identity, all read-only. A value not known yet
     leaves its row out. -->
{#snippet connectionCard()}
  <section class="card p-4 flex flex-col gap-2.5">
    <SectionHeader icon="server" title={ContractCopy.settingsConnectionTitle} subtitle={ContractCopy.settingsConnectionSubtitle} flush>
      <span class="flex items-center gap-[5px]">
        <ToneMark tone={pill.tone} />
        <span class="text-[11px] text-[var(--text-muted)]">{pill.label}</span>
      </span>
    </SectionHeader>
    {@render statusBox()}
    <!-- The relay is pinned (contract MANAGED_RELAY_URL; only the runtime
         SYNCDEN_RELAY_URL override re-points it). -->
    {#if status?.relay_url}
      <KeyValueRow label={ContractCopy.settingsServer} value={status.relay_url} selectable />
      <p class="text-[11px] text-[var(--text-faint)]">{ContractCopy.settingsServerNote}</p>
    {/if}
    <!-- The rule parts the relay from this device, so it needs both. -->
    {#if status?.relay_url && (deviceName || status.device_id || status.last_sync)}
      <div class="border-t border-[var(--surface-border)]"></div>
    {/if}
    {#if deviceName}
      <KeyValueRow label={ContractCopy.settingsDeviceName} value={deviceName} selectable />
    {/if}
    {#if status?.device_id}
      <KeyValueRow label={ContractCopy.settingsDeviceId} value={status.device_id} mono selectable />
    {/if}
    {#if status?.last_sync}
      <KeyValueRow label={ContractCopy.settingsLastSync} value={formatDateTime(status.last_sync)} />
    {/if}
  </section>
{/snippet}

<!-- The connection card's box: an informational one while `offline`, a red
     one for a terminal `error` (headline, the daemon's message when it adds
     to it, and the detail faint), nothing otherwise. -->
{#snippet statusBox()}
  {#if status?.status === 'offline'}
    {@const since = status.offline_since ? formatTime(status.offline_since) : null}
    <div class="flex items-start gap-1.5 p-2 bg-[var(--status-warning-bg)] rounded-[var(--radius-sm)]">
      <Icon name="info" class="w-[13px] h-[13px] text-[var(--status-warning)] shrink-0 mt-0.5" />
      <div class="flex flex-col gap-1">
        <p class="text-xs text-[var(--text-secondary)]">{relayOfflineBody(status.offline_reason)}</p>
        <!-- Hour and minute; a stamp that does not parse drops the line. -->
        {#if since}
          <p class="text-[11px] text-[var(--text-muted)]">{fillCopy(ContractCopy.settingsOfflineSince, { time: since })}</p>
        {/if}
      </div>
    </div>
  {:else if status?.status === 'error'}
    {@const err = status.error}
    {@const headline = relayErrorHeadline(err?.code)}
    <div class="flex items-start gap-1.5 p-2 bg-[var(--status-error-bg)] rounded-[var(--radius-sm)]">
      <Icon name="alert" class="w-[13px] h-[13px] text-[var(--status-error)] shrink-0 mt-0.5" />
      <div class="flex flex-col gap-1 min-w-0">
        <p class="text-xs font-medium text-[var(--status-error)]">{headline}</p>
        <!-- The daemon's message only when it adds to the headline (the
             "3/3" count, say). -->
        {#if err?.message && err.message !== headline}
          <p class="text-[11px] text-[var(--text-secondary)]">{err.message}</p>
        {/if}
        {#if err?.detail}
          <p class="font-mono text-[10px] text-[var(--text-faint)] truncate" title={err.detail}>{err.detail}</p>
        {/if}
      </div>
    </div>
  {/if}
{/snippet}

<!-- The app's version, selectable for a bug report, with a badge and the
     install command when a newer one is out (Home's foot line links here);
     then the logs and the configuration file, each opened by the system. -->
{#snippet aboutCard()}
  <section class="card p-4 flex flex-col gap-2.5">
    <SectionHeader icon="info" title={ContractCopy.settingsAboutTitle} flush />
    {#if versionStore.version}
      <div class="flex items-center gap-2 text-xs">
        <span class="text-[var(--text-muted)]">{ContractCopy.settingsVersion}</span>
        <span class="flex-1"></span>
        <span class="font-mono text-[var(--text-secondary)] select-text">v{versionStore.version}</span>
        {#if updateStore.info?.available}
          <span class="badge badge-neutral">{fillCopy(ContractCopy.settingsUpdateAvailable, { version: updateStore.info.version })}</span>
        {/if}
      </div>
    {/if}
    {#if updateStore.info?.available}
      <div class="flex flex-col items-start gap-1.5">
        <!-- The command's lead-in; the release page needs none. -->
        {#if updateStore.offersInstallCommand}
          <span class="text-[11px] text-[var(--text-muted)]">
            {fillCopy(ContractCopy.homeUpdateInstall, { version: updateStore.info.version })}
          </span>
        {/if}
        <InstallCommand />
      </div>
    {/if}
    <div class="border-t border-[var(--surface-border)]"></div>
    {@render toolRow(ContractCopy.settingsLogs, ContractCopy.settingsLogsDetail, ContractCopy.settingsShowLogs, 'config-file', showLogs)}
    {@render toolRow(ContractCopy.settingsConfigFile, ContractCopy.settingsConfigFileDetail, ContractCopy.settingsEditConfig, 'config-file', openConfigFile)}
  </section>
{/snippet}

{#snippet toolRow(title: string, detail: string, button: string, icon: IconName, action: () => void)}
  <div class="flex items-center gap-2.5">
    <div class="flex-1 min-w-0 flex flex-col gap-0.5">
      <span class="text-[13px] text-[var(--text-primary)]">{title}</span>
      <span class="font-mono text-[11px] text-[var(--text-muted)]">{detail}</span>
    </div>
    <button type="button" class="btn btn-secondary shrink-0" onclick={action}>
      <Icon name={icon} class="w-3 h-3" />{button}
    </button>
  </div>
{/snippet}

<SectionHeader icon={pageIcon('settings')} title={pageTitle('settings')} {subtitle} />

<div class="flex flex-wrap items-start" style:gap="{gap}px">
  <div class="flex-1 flex flex-col" style:gap="{gap}px" style:min-width="{ContractLayout.optionsColumnMinWidth}px">
    {@render generalCard()}
    {@render ignoreCard()}
  </div>
  <div class="flex-1 flex flex-col" style:gap="{gap}px" style:min-width="{ContractLayout.optionsColumnMinWidth}px">
    {@render connectionCard()}
    {@render aboutCard()}
  </div>
</div>
