<script lang="ts">
  import BrandMark from '@syncden/ui/components/BrandMark.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineBanner from './InlineBanner.svelte'
  import InstallCommand from './InstallCommand.svelte'
  import StatusGlyph from '@syncden/ui/components/StatusGlyph.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { daemonStore } from '../stores/daemon.svelte'
  import { loginStore } from '../stores/login.svelte'
  import { relayStore } from '../stores/relay.svelte'
  import { updateStore } from '../stores/update.svelte'
  import { fillCopy } from '@syncden/ui/utils/format'

  // The sign-in screen: Google sign-in, the browser step, and the device-limit
  // branch, with notices over the card and the relay's address under it. The
  // flow's state lives in `loginStore`; this only renders it.

  let relayUrl = $derived(relayStore.status?.relay_url || ContractCopy.gatesRelayNotConfigured)
</script>

<div class="h-screen overflow-y-auto bg-[var(--bg-primary)]">
  <div class="flex flex-col items-center gap-4 px-4 pb-4 pt-[88px]">
    <!-- A version mismatch with the sync service (Relaunch, not dismissible),
         and a newer version (dismissible). -->
    {#if daemonStore.mismatch || updateStore.showsNotice}
      <div class="w-full flex flex-col gap-2" style:max-width="{ContractLayout.gateNoticeWidth}px">
        {#if daemonStore.mismatch}
          {@const mismatch = daemonStore.mismatch}
          <InlineBanner
            kind="warning"
            icon="alert"
            message="{ContractCopy.homeRelaunchTitle}. {fillCopy(ContractCopy.homeRelaunchBody, { app: mismatch.gui, service: mismatch.daemon })}"
          >
            {#snippet trailing()}
              <button type="button" onclick={() => daemonStore.relaunch()} disabled={daemonStore.relaunching} class="btn btn-secondary">
                {ContractCopy.homeRelaunchAction}
              </button>
            {/snippet}
          </InlineBanner>
        {/if}
        {#if updateStore.info && updateStore.showsNotice}
          <InlineBanner
            kind="info"
            icon="download"
            message={fillCopy(ContractCopy.homeUpdateAvailable, { version: updateStore.info.version })}
            onDismiss={() => updateStore.dismiss()}
          >
            {#snippet below()}
              <InstallCommand />
            {/snippet}
          </InlineBanner>
        {/if}
      </div>
    {/if}

    <div class="card w-full p-7 flex flex-col items-center gap-3.5 text-center" style:max-width="{ContractLayout.centeredCardWidth}px">
      {#if loginStore.deviceLimit}
        {@const limit = loginStore.deviceLimit}
        <StatusGlyph icon="device" tone="warning" />
        <h1 class="text-[15px] font-semibold text-[var(--text-primary)]">{ContractCopy.relayErrorPillDeviceLimit}</h1>
        <p class="text-[13px] text-[var(--text-muted)]">
          {fillCopy(ContractCopy.gatesDeviceLimitBody, { current: String(limit.current), max: String(limit.max) })}
        </p>
        <!-- A refused open lands in `loginStore.error` under the buttons. -->
        <button type="button" onclick={() => loginStore.manageDevices()} class="btn btn-primary">
          <Icon name="external" class="w-3 h-3" />
          {ContractCopy.homeManageDevices}
        </button>
        <!-- A retry clears `deviceLimit` with the phase change, so the
             in-flight look is the Google button's, never this one's. -->
        <button type="button" onclick={() => loginStore.login()} disabled={loginStore.inFlight} class="btn btn-ghost">
          {ContractCopy.gatesTryAgain}
        </button>
      {:else if loginStore.phase === 'browser'}
        <!-- The daemon opened the browser, or tried to, and waits on its
             redirect. The URL is the fallback (a click selects it whole), and
             Cancel ends the attempt. -->
        <Icon name="sync" class="w-7 h-7 text-[var(--accent-primary)] animate-spin" />
        <h1 class="text-[15px] font-semibold text-[var(--text-primary)]">{ContractCopy.gatesBrowserTitle}</h1>
        <p class="text-[13px] text-[var(--text-muted)]">{ContractCopy.gatesBrowserBody}</p>
        <div class="w-full flex flex-col gap-1 text-left">
          <p class="text-[11px] text-[var(--text-muted)]">{ContractCopy.gatesBrowserFallback}</p>
          <code
            class="block truncate p-2 rounded-[var(--radius-sm)] bg-[var(--bg-primary)] font-mono text-[11px] text-[var(--text-secondary)] cursor-pointer select-all"
            title={ContractCopy.shellSelectToCopyHelp}
          >
            {loginStore.authUrl}
          </code>
        </div>
        <button type="button" onclick={() => loginStore.cancel()} disabled={loginStore.cancelling} class="btn btn-ghost">
          {ContractCopy.gatesCancel}
        </button>
      {:else}
        <BrandMark size={48} />
        <h1 class="text-[21px] font-semibold text-[var(--text-primary)]">{ContractCopy.gatesWelcomeTitle}</h1>
        <p class="text-[13px] text-[var(--text-muted)]">{ContractCopy.gatesWelcomeBody}</p>

        <!-- Google's light sign-in button. In flight the mark's slot holds the
             spinner. -->
        <button
          type="button"
          onclick={() => loginStore.login()}
          disabled={loginStore.inFlight}
          class="mt-1.5 w-full flex items-center justify-center gap-2.5 px-4 py-[9px] rounded bg-white text-[#1f1f1f] font-medium text-sm border border-[#747775] hover:bg-[#f2f2f2] transition-colors disabled:opacity-50 disabled:cursor-default"
        >
          {#if loginStore.inFlight}
            <Icon name="sync" class="w-[18px] h-[18px] animate-spin text-[#747775]" />
          {:else}
            <Icon name="google" class="w-[18px] h-[18px]" />
          {/if}
          {loginStore.inFlight ? ContractCopy.gatesSigningIn : ContractCopy.gatesSignInWithGoogle}
        </button>
      {/if}

      <!-- A failed sign-in, cancel or dashboard open. -->
      {#if loginStore.error}
        <p class="text-xs text-[var(--status-error)]">{loginStore.error}</p>
      {/if}
    </div>

    <p class="font-mono text-[11px] text-[var(--text-faint)] select-text">
      {fillCopy(ContractCopy.gatesRelay, { url: relayUrl })}
    </p>
  </div>
</div>
