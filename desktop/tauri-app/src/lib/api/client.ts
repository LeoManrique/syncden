import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { Menu } from '@tauri-apps/api/menu'
import type {
  AccountDevicesResponse, AddFolderRequest, BillingMeResponse,
  ConfigResponse, ErrorResponse, EventKind, FileEventInfo, FolderMode, FolderRulesResponse, FolderWatchStatus,
  LoginResponse,
  PendingDownloadsResponse, PendingUploadsResponse, RelayStatusInfo, RemoteFilesResponse, SyncStats,
  TrackedFile,
} from '@syncden/ui/contract/types'
import type { DaemonPhase, DashboardPage, Environment, UpdateInfo, VersionMismatch, WindowVisibility } from './host'

// The host's rejection message when no daemon is reachable (src-tauri
// `state::ERR_DAEMON_NOT_RUNNING`).
export const ERR_DAEMON_NOT_RUNNING = 'syncdend is not running'
// The host's rejection message when a command's own deadline elapsed
// (`ipc/client.rs` `IpcError::Timeout`).
export const ERR_REQUEST_TIMED_OUT = 'ipc: request timed out'
// The host's rejection message when the daemon's reply ran past the
// contract's `IPC_MAX_BODY_BYTES` and was refused whole (`ipc/client.rs`
// `IpcError::TooLarge`). The daemon answered, so it is not "unreachable".
export const ERR_RESPONSE_TOO_LARGE = 'ipc: response too large'

// Whether a rejected command failed to reach the daemon, as opposed to the
// daemon answering with a failure (a daemon-side reply is `ipc: <status> <body>`).
export function isDaemonUnreachable(err: unknown): boolean {
  const message = String(err)
  return (
    message === ERR_DAEMON_NOT_RUNNING ||
    message.startsWith('ipc transport:') ||
    message === ERR_REQUEST_TIMED_OUT
  )
}

// A rejected command's daemon-side reply: `message` is the `ErrorResponse`
// text, or `HTTP <status>` when the body is not that shape. `null` when the
// daemon did not answer or the error is host-local.
export function daemonError(err: unknown): { status: number; message: string } | null {
  const match = /^ipc: (\d{3}) ([\s\S]*)$/.exec(String(err))
  if (!match) return null
  const status = Number(match[1])
  return { status, message: errorResponseText(match[2]) ?? `HTTP ${status}` }
}

// The contract's `ErrorResponse.error`, or `null` when `body` is not that shape.
function errorResponseText(body: string): string | null {
  try {
    const parsed: unknown = JSON.parse(body)
    if (typeof parsed === 'object' && parsed !== null && typeof (parsed as ErrorResponse).error === 'string') {
      return (parsed as ErrorResponse).error
    }
  } catch {
    // Not JSON at all.
  }
  return null
}

// The fixed copy shown for these failure classes instead of the host's raw text.
export const TIMED_OUT_DETAIL = 'the request timed out'
export const UNREACHABLE_DETAIL = "the sync service isn't reachable"
export const TOO_LARGE_DETAIL = 'the response was too large'

// The text after "Couldn't <do>: " for a rejected command: the daemon's
// message when it answered, the fixed copy above for a timeout, an
// unreachable daemon or an oversized reply, otherwise the error's own text.
export function userDetail(err: unknown): string {
  const daemon = daemonError(err)
  if (daemon) return daemon.message
  if (String(err) === ERR_REQUEST_TIMED_OUT) return TIMED_OUT_DETAIL
  if (String(err) === ERR_RESPONSE_TOO_LARGE) return TOO_LARGE_DETAIL
  if (isDaemonUnreachable(err)) return UNREACHABLE_DETAIL
  return String(err)
}

// The events the host makes itself, carrying their payload bare. Every other
// name is a forwarded daemon event, which the host emits as an `EventFrame`.
// `stream:resync` tells stores to re-fetch their snapshot.
const HOST_EVENTS = ['stream:resync', 'window:visibility', 'daemon:version-mismatch'] as const
type HostEventName = (typeof HOST_EVENTS)[number]

// Every event name a store can subscribe to: the forwarded daemon events
// (`daemon:hello` is consumed by the host) and the host's own events.
export type EventName = Exclude<`${EventKind}`, 'daemon:hello'> | HostEventName

// One event as a store receives it: the payload plus the bus id the daemon
// stamped on its record, which orders it against a snapshot's `head_id`.
// A host event has no id.
export interface EventFrame<T = unknown> {
  id: number | null
  payload: T
}

type Handler = (frame: EventFrame<any>) => void

// One item of a native popup menu (`popupMenu`).
export interface MenuEntry {
  text: string
  enabled?: boolean
  action: () => void
}

function isHostEvent(event: EventName): event is HostEventName {
  return (HOST_EVENTS as readonly string[]).includes(event)
}

// The bridge to the Tauri host, and the only file that imports the Tauri
// runtime. Each method maps to one host command; daemon events arrive on the
// Tauri event bus under their daemon-defined names.
class IPCClient {
  // Single Tauri listener per event name, fanned out to multiple local
  // handlers. The native listener is never torn down; unsubscribe only removes
  // the handler from the local fan-out map by id.
  #handlers = new Map<EventName, Map<number, Handler>>()
  #nextHandlerId = 1
  // One pending `listen()` per native listener; `listenersReady` awaits them.
  #registrations: Promise<unknown>[] = []
  // The last popup menu, released when the next one opens: by then it is
  // closed and its picked item's action has run.
  #lastMenu: Menu | null = null

  subscribe<T = any>(event: EventName, handler: (payload: T) => void): () => void {
    return this.subscribeFrames<T>(event, (frame) => handler(frame.payload))
  }

  // The same, handing each handler the whole frame, bus id included: for a
  // store that orders live events against a snapshot's `head_id`.
  subscribeFrames<T = any>(event: EventName, handler: (frame: EventFrame<T>) => void): () => void {
    let bucket = this.#handlers.get(event)
    if (!bucket) {
      bucket = new Map()
      this.#handlers.set(event, bucket)
      // An event emitted before listen() resolves is dropped; callers await
      // `listenersReady()` before fetching their baseline.
      this.#registrations.push(
        listen(event, (e) => {
          const frame = isHostEvent(event) ? { id: null, payload: e.payload } : (e.payload as EventFrame)
          for (const fn of bucket!.values()) fn(frame)
        }),
      )
    }
    const id = this.#nextHandlerId++
    bucket.set(id, handler as Handler)
    return () => {
      bucket!.delete(id)
    }
  }

  // Resolves once every listener registered so far is live on the host.
  listenersReady(): Promise<void> {
    return Promise.all(this.#registrations).then(() => undefined)
  }

  // Daemon service (host-local). `awaitDaemon` resolves once the launch
  // attempt has settled; `retryDaemon` re-runs it (the unavailable card's Retry).
  awaitDaemon() { return invoke<DaemonPhase>('await_daemon') }
  retryDaemon() { return invoke<DaemonPhase>('retry_daemon') }
  // The host's latched mid-session version mismatch, if any: the event
  // `daemon:version-mismatch` reaches only a webview already listening.
  getVersionMismatch() { return invoke<VersionMismatch | null>('get_version_mismatch') }
  // The window's current visibility sample: `window:visibility` goes out on
  // change only.
  getWindowVisibility() { return invoke<WindowVisibility>('get_window_visibility') }
  // Appends a webview failure to the host's log file; the stores go through `logWarn` / `logError` (`lib/log.ts`) rather than
  // calling this.
  reportError(level: 'warn' | 'error', scope: string, message: string) {
    return invoke<void>('report_error', { level, scope, message })
  }

  // Config
  getConfig() { return invoke<ConfigResponse>('get_config') }
  getAccountDevices() { return invoke<AccountDevicesResponse>('get_account_devices') }
  // `ignore`, `mode` and `include` are the folder's own rules, each list in
  // order; the daemon refuses the whole add when one line is invalid.
  // Without `replace` they join the rules a folder another device syncs
  // already holds; with it they become its whole rules on every device.
  addFolder(request: AddFolderRequest) {
    return invoke<void>('add_folder', { request })
  }
  // A folder's stored rules, configured here or not: what the Add folder
  // sheet shows for a folder another device syncs.
  folderRules(id: string) { return invoke<FolderRulesResponse>('folder_rules', { folderId: id }) }
  // The description is the one field a folder edit changes: id and path are
  // immutable once registered.
  updateFolder(id: string, desc: string) {
    return invoke<void>('update_folder', { id, description: desc })
  }
  removeFolder(id: string) { return invoke<void>('remove_folder', { id }) }
  // Both reject on a missing daemon or an unknown folder.
  pauseFolder(id: string) { return invoke<void>('pause_folder', { folderId: id }) }
  resumeFolder(id: string) { return invoke<void>('resume_folder', { folderId: id }) }
  // Makes `mode`, `include` and the skip list `patterns`, each in order, a
  // folder's whole rules.
  replaceFolderRules(folderId: string, patterns: string[], mode: FolderMode, include: string[]) {
    return invoke<void>('replace_ignore', { folderId, patterns, mode, include })
  }
  // Makes `patterns`, in order, the whole global skip list, which has no
  // mode and no include list.
  replaceGlobalIgnore(patterns: string[]) {
    return invoke<void>('replace_ignore', { folderId: null, patterns, mode: null, include: [] })
  }
  openConfigFile() { return invoke<void>('open_config_file') }
  // Reveals the logs in the file manager.
  showLogs() { return invoke<void>('show_logs') }
  openFolderDialog() { return invoke<string>('open_folder_dialog') }

  // Watch statuses
  getAllFolderWatchStatuses() { return invoke<FolderWatchStatus[]>('get_all_folder_watch_statuses') }

  // Files
  getTrackedFiles(folder = '') { return invoke<TrackedFile[]>('get_tracked_files', { folder }) }
  getSyncStats(folder = '') { return invoke<SyncStats>('get_sync_stats', { folder }) }
  openFileInExplorer(folderId: string, relPath: string) { return invoke<void>('open_file_in_explorer', { folderId, relativePath: relPath }) }
  // Opens the folder itself in the file manager.
  openFolder(folderId: string) { return invoke<void>('open_folder', { folderId }) }

  // What this device last sent or received of each file, for the file
  // inspector.
  getRemoteFiles(folder = '') { return invoke<RemoteFilesResponse>('get_remote_files', { folder }) }
  deleteRemoteFile(fileIdentityId: string, syncFolder: string) {
    return invoke<void>('delete_remote_file', { fileIdentityId, syncFolder })
  }

  // Activity
  // The newest `limit` Activity rows of every folder, or only `folder`'s.
  getRecentEvents(limit: number, folder: string | null) {
    return invoke<FileEventInfo[]>('get_recent_events', { limit, folder: folder ?? '' })
  }
  // Empties the Activity ring, or only `folder`'s rows.
  clearEvents(folder: string | null) { return invoke<void>('clear_events', { folder: folder ?? '' }) }

  // Queue
  getPendingUploads() { return invoke<PendingUploadsResponse>('get_pending_uploads') }
  getPendingDownloads() { return invoke<PendingDownloadsResponse>('get_pending_downloads') }

  // Relay / auth
  getRelayStatus() { return invoke<RelayStatusInfo>('get_relay_status') }
  // Long-blocking: the daemon runs the browser OAuth flow and bounds it itself
  // (the contract's LOGIN_FLOW_TIMEOUT); the host's deadline is that bound plus
  // grace, so the daemon's answer is what ends the call.
  login() { return invoke<LoginResponse>('login') }
  // Ends the in-flight login: the daemon closes its loopback listener and the
  // blocking `login()` resolves with `cancelled: true`. Always 200 daemon-side
  // (a no-op when nothing is in flight); rejects only when the daemon cannot
  // be reached.
  cancelLogin() { return invoke<void>('cancel_login') }
  logout() { return invoke<void>('logout') }
  // Opens a web dashboard page under the relay the daemon is pinned to;
  // rejects only when the browser can't be opened.
  openWebDashboard(page: DashboardPage) { return invoke<void>('open_web_dashboard', { page }) }

  // The account's plan and usage; plans are bought and managed on the web
  // dashboard.
  getBillingMe() { return invoke<BillingMeResponse>('get_billing_me') }

  // Autostart (launch-at-login; daemon-owned preference + OS registration).
  // The read resolves `null` (unknown) when the host has no daemon client or
  // the call failed.
  isAutostartEnabled() { return invoke<boolean | null>('is_autostart_enabled') }
  setAutostartEnabled(enabled: boolean) { return invoke<void>('set_autostart_enabled', { enabled }) }

  // App (host-local)
  getVersion() { return invoke<string>('get_version') }
  checkForUpdate() { return invoke<UpdateInfo>('check_for_update') }
  // Exits and starts the same bundle again (the relaunch issue's action).
  relaunch() { return invoke<void>('relaunch') }
  getEnvironment() { return invoke<Environment>('get_environment') }
  openExternalUrl(url: string) { return invoke<void>('open_external_url', { url }) }

  // Shows a native menu at the pointer: a folder row's context menu and its
  // "…" button. An item's action runs when it is picked.
  async popupMenu(entries: MenuEntry[]): Promise<void> {
    const menu = await Menu.new({
      items: entries.map((entry) => ({ text: entry.text, enabled: entry.enabled ?? true, action: () => entry.action() })),
    })
    const previous = this.#lastMenu
    this.#lastMenu = menu
    if (previous) void previous.close()
    await menu.popup()
  }
}

export const client = new IPCClient()
