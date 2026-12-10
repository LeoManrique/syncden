import { client } from './api/client'
import { logError } from './log'
import { daemonStore } from './stores/daemon.svelte'
import { configStore } from './stores/config.svelte'
import { relayStore } from './stores/relay.svelte'
import { loginStore } from './stores/login.svelte'
import { watchStatusStore } from './stores/watchStatus.svelte'
import { activityStore, changesStore } from './stores/activity.svelte'
import { queueStore } from './stores/queue.svelte'
import { filesStore } from './stores/files.svelte'
import { devicesStore } from './stores/devices.svelte'
import { billingStore } from './stores/billing.svelte'
import { summaryStore } from './stores/summary.svelte'
import { windowStore } from './stores/window.svelte'
import { navStore } from './stores/nav.svelte'

// A daemon-backed store's two-phase start: `listen` registers its event
// handlers, `prime` performs its baseline fetch (a store whose screen loads on
// mount has none).
interface DataStore {
  listen(): void
  prime?(): unknown
}

// The daemon store's listener first (it carries the host's version-mismatch
// event), then the gating stores (config, relay), then the window's
// visibility the polls read, then the rest (the login store only listens:
// its state starts with the user's click).
const DATA_STORES: DataStore[] = [
  daemonStore,
  configStore,
  relayStore,
  windowStore,
  loginStore,
  watchStatusStore,
  activityStore,
  changesStore,
  queueStore,
  filesStore,
  devicesStore,
  billingStore,
  summaryStore,
]

let dataStoresStarted = false

// Registers every store's listeners, awaits them, then starts the baseline
// fetches, so no push is lost in between. Runs once per webview.
export async function startDataStores(): Promise<void> {
  if (dataStoresStarted) return
  dataStoresStarted = true
  // A folder's page closes with the folder, and so does Activity's filter
  // on it.
  configStore.onChange(() => {
    const ids = new Set(configStore.folders.map((folder) => folder.id))
    navStore.forgetFolders(ids)
    activityStore.forgetFolders(ids)
  })
  for (const store of DATA_STORES) store.listen()
  try {
    await client.listenersReady()
  } catch (err) {
    logError('startup.listeners', err)
  }
  for (const store of DATA_STORES) void store.prime?.()
}

// The app's daemon-gated start: wait for the launch attempt to settle, then
// bring the data up if the daemon is there. The daemon-unavailable card
// re-enters through `retryDaemon`.
export async function startApp(): Promise<void> {
  await daemonStore.settle()
  if (daemonStore.isReady) await startDataStores()
}

export async function retryDaemon(): Promise<void> {
  await daemonStore.retry()
  if (daemonStore.isReady) await startDataStores()
}
