<script lang="ts">
  import { onMount } from 'svelte'
  import Sidebar from './lib/components/Sidebar.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import LoginScreen from './lib/components/LoginScreen.svelte'
  import ErrorGate from './lib/components/ErrorGate.svelte'
  import LoadingGate from './lib/components/LoadingGate.svelte'
  import BackLink from './lib/components/BackLink.svelte'
  import SheetHost from './lib/components/SheetHost.svelte'

  import AccountPage from './pages/AccountPage.svelte'
  import ActivityPage from './pages/ActivityPage.svelte'
  import FilesPage from './pages/FilesPage.svelte'
  import FolderPage from './pages/FolderPage.svelte'
  import HomePage from './pages/HomePage.svelte'
  import SettingsPage from './pages/SettingsPage.svelte'
  import SyncDetailsPage from './pages/SyncDetailsPage.svelte'

  import { daemonStore } from './lib/stores/daemon.svelte'
  import { configStore } from './lib/stores/config.svelte'
  import { relayStore } from './lib/stores/relay.svelte'
  import { folderOf, navStore } from './lib/stores/nav.svelte'
  import { platformStore } from './lib/stores/platform.svelte'
  import { updateStore } from './lib/stores/update.svelte'
  import { versionStore } from './lib/stores/version.svelte'
  import { themeStore } from './lib/stores/theme.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import { retryDaemon, startApp } from './lib/startup'
  import { ContractCopy } from '@syncden/ui/contract/copy'

  // The host-local stores start at once (theme before anything paints); the
  // daemon-backed ones start through `startApp` once the daemon phase settles.
  themeStore.init()
  tickStore.init()
  versionStore.init()
  updateStore.init()
  void platformStore.load()
  onMount(() => {
    void startApp()
  })

  // The outermost gate: the daemon phase. While the host's service attempt runs
  // the root says so; a failed attempt offers a Retry with the reason behind a
  // disclosure.
  let starting = $derived(daemonStore.phase.phase === 'starting')
  let unavailableDetail = $derived(
    daemonStore.phase.phase === 'unavailable' ? daemonStore.phase.detail : null,
  )

  // Loading lasts until both the config and the relay status have arrived, so
  // the sign-in screen never flashes while `authenticated` is still unknown.
  let appLoading = $derived(starting || configStore.loading || !relayStore.loaded)

  // Until the daemon holds auth tokens the whole app is the sign-in screen.
  // Going offline keeps `authenticated` true, so it does not sign out.
  let notOnboarded = $derived(!relayStore.status?.authenticated)

  // The one screen the root shows, in gating order. The main shell is the
  // last: every gate before it fills the window.
  type RootScreen = 'daemonUnavailable' | 'loading' | 'configError' | 'signIn' | 'shell'
  let screen = $derived<RootScreen>(
    unavailableDetail !== null
      ? 'daemonUnavailable'
      : appLoading
        ? 'loading'
        : configStore.error
          ? 'configError'
          : notOnboarded
            ? 'signIn'
            : 'shell',
  )

  // The next account starts on Home, not on the page the last one signed
  // out from.
  $effect(() => {
    if (notOnboarded) navStore.go('home')
  })

  // The folder a pushed folder page shows.
  let pageFolder = $derived(folderOf(navStore.page))

  // The Settings shortcut toggles the Settings page, which lives in the main
  // shell: on every gate it does nothing.
  function handleAppKey(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key === ',') {
      e.preventDefault()
      if (screen === 'shell') navStore.toggleSettings()
    }
  }
</script>

<svelte:window onkeydown={handleAppKey} />

{#if screen === 'daemonUnavailable' && unavailableDetail !== null}
  <ErrorGate
    title={ContractCopy.gatesServiceTitle}
    message={ContractCopy.gatesServiceBody}
    detail={unavailableDetail}
    onRetry={retryDaemon}
  />
{:else if screen === 'loading'}
  <!-- One gate across the daemon phase and the first loads, so the spinner's
       grace runs once. -->
  <LoadingGate label={starting ? ContractCopy.gatesStarting : ContractCopy.gatesLoading} />
{:else if screen === 'configError' && configStore.error}
  <ErrorGate
    title={ContractCopy.gatesConfigTitle}
    message={ContractCopy.gatesConfigBody}
    detail={configStore.error}
    onRetry={() => configStore.prime()}
  />
{:else if screen === 'signIn'}
  <LoginScreen />
{:else}
  <div class="h-screen flex bg-[var(--bg-primary)] overflow-hidden">
    <Sidebar />

    <div class="flex-1 flex flex-col min-w-0 overflow-hidden">
      <!-- Every page sits in a page column. A pushed page has a back link
           over it. -->
      {#if navStore.page === 'home'}
        <PageColumn><HomePage /></PageColumn>
      {:else if navStore.page === 'files'}
        <!-- Its browser fills the window's height, beside the picked file's
             details. -->
        <PageColumn scrolls={false}><FilesPage /></PageColumn>
      {:else if pageFolder !== null}
        <PageColumn>
          <BackLink />
          {#key pageFolder}
            <FolderPage folderId={pageFolder} />
          {/key}
        </PageColumn>
      {:else if navStore.page === 'account'}
        <PageColumn><AccountPage /></PageColumn>
      {:else if navStore.page === 'settings'}
        <PageColumn><SettingsPage /></PageColumn>
      {:else if navStore.page === 'activity'}
        <!-- Its list scrolls under its header, beside the picked change's
             details. -->
        <PageColumn scrolls={false}><ActivityPage /></PageColumn>
      {:else if navStore.page === 'syncDetails'}
        <PageColumn>
          <BackLink />
          <SyncDetailsPage />
        </PageColumn>
      {/if}
    </div>
  </div>
  <SheetHost />
{/if}
