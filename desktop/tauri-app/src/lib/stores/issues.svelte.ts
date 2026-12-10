import { ContractCopy } from '@syncden/ui/contract/copy'
import {
  configDamageBody,
  configDamageCopy,
  fileSizeLimitLabel,
  relayErrorPillLabel,
  relayOfflinePillLabel,
  watchStatusExplanation,
} from '../config/statusConfig'
import { fillCopy, formatSize, formatTime, joinNames, planTitle } from '@syncden/ui/utils/format'
import { billingStore } from './billing.svelte'
import { configStore } from './config.svelte'
import { daemonStore } from './daemon.svelte'
import { navStore } from './nav.svelte'
import { queueStore, type FolderQueue } from './queue.svelte'
import { relayStore } from './relay.svelte'
import { watchStatusStore } from './watchStatus.svelte'
import type { VersionMismatch } from '../api/host'
import type { ConfigDamage, RelayErrorInfo } from '@syncden/ui/contract/types'
import type { IconName } from '@syncden/ui/components/icons'
import type { StatusTone } from '@syncden/ui/components/tone'

/**
 * Something that needs the user. `issueStore` lists the current ones in
 * rank order, most urgent first:
 * - `configDamaged`: the configuration file couldn't be used, so no folder
 *   syncs until it is repaired.
 * - `relaunch`: the app and its sync service are different builds.
 * - `account`: the relay refused this device (an expired session, a plan
 *   limit or another terminal error), so every folder stops.
 * - `foldersUnavailable`: folders whose location can't be watched.
 * - `offline`: no connection; changes wait here and sync on their own later.
 *   `since` is the relay's RFC 3339 time, `waiting` the listed queue rows.
 * - `storageFull`: uploads the account's storage refused; they retry until
 *   there is room.
 * - `failed`: files the sync service keeps retrying for any other reason,
 *   and their folders.
 * - `tooLarge`: uploads over the plan's per-file limit, parked until they
 *   fit, and their folders.
 * - `paused`: paused folders.
 * - `storageAlmostFull`: the plan's storage is at or above the warning; not
 *   listed while it is already full.
 * Folder ids are in config order.
 */
export type Issue =
  | { kind: 'configDamaged'; damage: ConfigDamage }
  | { kind: 'relaunch'; mismatch: VersionMismatch }
  | { kind: 'account'; error?: RelayErrorInfo }
  | { kind: 'foldersUnavailable'; ids: string[] }
  | { kind: 'offline'; reason?: string; since?: string; waiting: number }
  | { kind: 'storageFull'; count: number }
  | { kind: 'failed'; count: number; folders: string[] }
  | { kind: 'tooLarge'; count: number; folders: string[] }
  | { kind: 'paused'; ids: string[] }
  | { kind: 'storageAlmostFull'; percent: number }

/** An error stops syncing or loses a file's change; a warning waits. */
export function isErrorIssue(issue: Issue): boolean {
  switch (issue.kind) {
    case 'configDamaged':
    case 'account':
    case 'foldersUnavailable':
    case 'storageFull':
    case 'failed':
      return true
    case 'relaunch':
    case 'offline':
    case 'tooLarge':
    case 'paused':
    case 'storageAlmostFull':
      return false
  }
}

/**
 * The folders an issue touches, for the rows that fade on Home while the
 * card shows it; null when it is not about some folders (every folder
 * stops, or none is involved).
 */
export function issueFolderIds(issue: Issue): string[] | null {
  switch (issue.kind) {
    case 'foldersUnavailable':
    case 'paused':
      return issue.ids
    case 'failed':
    case 'tooLarge':
      return issue.folders
    case 'configDamaged':
    case 'relaunch':
    case 'account':
    case 'offline':
    case 'storageFull':
    case 'storageAlmostFull':
      return null
  }
}

/**
 * The few words the status line and the card's "Also" line say about an
 * issue, its folders by name.
 */
export function issueShort(issue: Issue): string {
  switch (issue.kind) {
    case 'configDamaged':
      return ContractCopy.statusConfigDamaged
    case 'relaunch':
      return ContractCopy.statusRelaunch
    case 'account':
      return relayErrorPillLabel(issue.error?.code)
    case 'foldersUnavailable':
      return issue.ids.length === 1
        ? fillCopy(ContractCopy.statusFolderUnavailable, { name: configStore.nameOf(issue.ids[0]) })
        : fillCopy(ContractCopy.statusFoldersUnavailable, { count: issue.ids.length })
    case 'offline':
      return relayOfflinePillLabel(issue.reason)
    case 'storageFull':
      return ContractCopy.statusStorageFull
    case 'failed':
      return issue.count === 1
        ? ContractCopy.statusFileFailed
        : fillCopy(ContractCopy.statusFilesFailed, { count: issue.count })
    case 'tooLarge':
      return issue.count === 1
        ? ContractCopy.statusFileTooLarge
        : fillCopy(ContractCopy.statusFilesTooLarge, { count: issue.count })
    case 'paused':
      return issue.ids.length === 1
        ? fillCopy(ContractCopy.statusFolderPaused, { name: configStore.nameOf(issue.ids[0]) })
        : fillCopy(ContractCopy.statusFoldersPaused, { count: issue.ids.length })
    case 'storageAlmostFull':
      return fillCopy(ContractCopy.statusStorageAlmostFull, { percent: issue.percent })
  }
}

/** The one button that fixes an issue. Home's status card performs it. */
export type IssueAction =
  | { kind: 'openConfigFile' }
  | { kind: 'relaunch' }
  // Signs out, so the sign-in screen opens.
  | { kind: 'signInAgain' }
  // The web dashboard's devices.
  | { kind: 'manageDevices' }
  // The web dashboard's Plan & billing page.
  | { kind: 'managePlan' }
  // Settings, whose Connection card shows a relay error's details.
  | { kind: 'showConnection' }
  // Sync details, where the retrying and the too-large files are.
  | { kind: 'showFiles'; count: number }
  // The page of a folder that isn't syncing.
  | { kind: 'showFolder'; id: string }
  | { kind: 'resume'; ids: string[] }

export function issueActionLabel(action: IssueAction): string {
  switch (action.kind) {
    case 'openConfigFile':
      return configDamageCopy.cta
    case 'relaunch':
      return ContractCopy.homeRelaunchAction
    case 'signInAgain':
      return ContractCopy.homeSignInAgain
    case 'manageDevices':
      return ContractCopy.homeManageDevices
    case 'managePlan':
      return ContractCopy.homeManagePlan
    case 'showConnection':
      return ContractCopy.homeShowConnection
    case 'showFiles':
      return action.count === 1 ? ContractCopy.homeShowFile : ContractCopy.homeShowFiles
    case 'showFolder':
      return ContractCopy.homeShowFolder
    case 'resume':
      return ContractCopy.homeResume
  }
}

/**
 * What the app is doing when no issue needs the user. `syncing` counts the
 * listed queue rows that are neither retrying nor too large.
 */
export type CalmState =
  | { kind: 'noFolders' }
  | { kind: 'syncing'; files: number }
  | { kind: 'upToDate' }
  | { kind: 'connecting' }
  | { kind: 'disconnected' }

/**
 * The app's one status line, under the sidebar's brand: the top issue in a
 * few words, or what the app is doing.
 */
export interface StatusLine {
  text: string
  tone: StatusTone
}

/**
 * What Home's status card says: an issue, or the calm state.
 */
export interface StatusCardContent {
  tone: StatusTone
  icon: IconName
  title: string
  body: string
  /** A muted technical line (a path, the daemon's own error). */
  detail?: string
  /** Muted plain lines: since when, how much waits, which folders. */
  notes: string[]
  action?: IssueAction
  /** A second, lesser way out beside `action`, such as an upgrade. */
  secondaryAction?: IssueAction
  /** The indeterminate bar and the Details link, while files move. */
  showsProgress: boolean
  /**
   * The facts line under the divider; hidden while nothing can be counted
   * (no folder, or a configuration that couldn't be read).
   */
  showsFacts: boolean
}

function card(
  tone: StatusTone,
  icon: IconName,
  title: string,
  body: string,
  extra: Partial<StatusCardContent> = {},
): StatusCardContent {
  return { tone, icon, title, body, notes: [], showsProgress: false, showsFacts: true, ...extra }
}

/** The configured folders whose watch status is `status`, in config order. */
function folderIdsWatching(status: string): string[] {
  return (configStore.config?.folders ?? [])
    .map((folder) => folder.id)
    .filter((id) => watchStatusStore.statuses[id]?.status === status)
}

function syncingWords(files: number): string {
  return files === 1 ? ContractCopy.statusSyncingFile : fillCopy(ContractCopy.statusSyncingFiles, { count: files })
}

/**
 * "Affects tesis and notes" when an issue touches some folders but not all;
 * nothing when it touches every one, since the card says so.
 */
function affects(ids: string[]): string[] {
  const total = configStore.config?.folders.length ?? 0
  if (ids.length === 0 || ids.length >= total) return []
  return [fillCopy(ContractCopy.homeAffects, { names: joinNames(ids.map((id) => configStore.nameOf(id))) })]
}

/**
 * A relay refusal in the card's words. The daemon's message is shown only
 * for an error the app has no words of its own for.
 */
function accountCard(error?: RelayErrorInfo): StatusCardContent {
  switch (error?.code) {
    case 'unauthorized':
      return card('error', 'account', ContractCopy.homeSessionExpiredTitle, ContractCopy.homeSessionExpiredBody, {
        action: { kind: 'signInAgain' },
      })
    case 'device_limit_exceeded':
      return card('error', 'device', ContractCopy.relayErrorHeadlineDeviceLimit, ContractCopy.homeDeviceLimitBody, {
        action: { kind: 'manageDevices' },
      })
    default:
      return card('error', 'alert', ContractCopy.relayErrorHeadlineOther, ContractCopy.homeRelayErrorBody, {
        detail: error?.message || undefined,
        action: { kind: 'showConnection' },
      })
  }
}

/**
 * The too-large card's body: the wait, an upgrade only when a larger plan
 * would take the files (`upgradeRaises`), and the plan's limit while the
 * relay has published one (`maxFileSize`).
 */
function tooLargeBody(upgradeRaises: boolean, maxFileSize: number | undefined): string {
  const body = upgradeRaises ? ContractCopy.homeTooLargeBodyUpgrade : ContractCopy.homeTooLargeBody
  const limit = fileSizeLimitLabel(maxFileSize)
  return limit ? `${body} ${fillCopy(ContractCopy.homeTooLargeLimit, { size: limit })}` : body
}

/** The card for an issue. */
function issueCard(issue: Issue): StatusCardContent {
  switch (issue.kind) {
    case 'configDamaged':
      return card(
        'error',
        'config-file',
        configDamageCopy.headline,
        `${configDamageBody[issue.damage.reason]} ${configDamageCopy.preserved}`,
        { detail: `${issue.damage.path}\n${issue.damage.detail}`, action: { kind: 'openConfigFile' }, showsFacts: false },
      )
    case 'relaunch':
      return card(
        'warning',
        'refresh',
        ContractCopy.homeRelaunchTitle,
        fillCopy(ContractCopy.homeRelaunchBody, { app: issue.mismatch.gui, service: issue.mismatch.daemon }),
        { action: { kind: 'relaunch' } },
      )
    case 'account':
      return accountCard(issue.error)
    case 'foldersUnavailable': {
      if (issue.ids.length === 1) {
        const id = issue.ids[0]
        const watch = watchStatusStore.statuses[id]
        return card(
          'error',
          'folder',
          issueShort(issue),
          watchStatusExplanation('error', watch?.reason) ?? ContractCopy.watchExplainError,
          {
            detail: configStore.config?.folders.find((folder) => folder.id === id)?.path,
            action: { kind: 'showFolder', id },
          },
        )
      }
      return card('error', 'folder', issueShort(issue), ContractCopy.homeFoldersUnavailableBody, {
        notes: affects(issue.ids),
      })
    }
    case 'offline': {
      const parts: string[] = []
      const time = issue.since ? formatTime(issue.since) : null
      if (time) parts.push(fillCopy(ContractCopy.homeOfflineSince, { time }))
      if (issue.waiting > 0) {
        parts.push(
          issue.waiting === 1
            ? ContractCopy.homeChangeWaiting
            : fillCopy(ContractCopy.homeChangesWaiting, { count: issue.waiting }),
        )
      }
      const server = issue.reason === 'server'
      return card(
        'warning',
        'cloud',
        server ? ContractCopy.homeOfflineTitleServer : ContractCopy.homeOfflineTitleOther,
        server ? ContractCopy.homeOfflineBodyServer : ContractCopy.homeOfflineBodyOther,
        { notes: parts.length > 0 ? [parts.join(' · ')] : [] },
      )
    }
    case 'storageFull':
      return card('error', 'cloud', ContractCopy.homeStorageFullTitle, ContractCopy.homeStorageFullBody, {
        action: { kind: 'managePlan' },
      })
    case 'failed':
      return card('error', 'alert', issueShort(issue), ContractCopy.homeFailedBody, {
        notes: affects(issue.folders),
        action: { kind: 'showFiles', count: issue.count },
      })
    case 'tooLarge': {
      const relay = relayStore.status
      const upgradeRaises = relay?.upgrade_raises_max_file_size ?? false
      return card('warning', 'alert', issueShort(issue), tooLargeBody(upgradeRaises, relay?.max_file_size), {
        notes: affects(issue.folders),
        action: { kind: 'showFiles', count: issue.count },
        secondaryAction: upgradeRaises ? { kind: 'managePlan' } : undefined,
      })
    }
    case 'paused':
      return card(
        'warning',
        'pause',
        issue.ids.length === 1
          ? fillCopy(ContractCopy.homePausedTitleOne, { name: configStore.nameOf(issue.ids[0]) })
          : fillCopy(ContractCopy.homePausedTitleMany, { count: issue.ids.length }),
        issue.ids.length === 1
          ? ContractCopy.homePausedBodyOne
          : fillCopy(ContractCopy.homePausedBodyMany, { names: joinNames(issue.ids.map((id) => configStore.nameOf(id))) }),
        { action: { kind: 'resume', ids: issue.ids } },
      )
    case 'storageAlmostFull': {
      const me = billingStore.me
      return card(
        'warning',
        'cloud',
        ContractCopy.homeStorageTitle,
        fillCopy(ContractCopy.homeStorageBody, {
          percent: issue.percent,
          quota: formatSize(me?.storage_bytes_quota ?? 0),
          plan: planTitle(me?.plan_name ?? '', me?.plan_id ?? ''),
        }),
        { action: { kind: 'managePlan' } },
      )
    }
  }
}

/**
 * The configured folders whose listed queue rows `count` picks, in config
 * order.
 */
function folderIdsWithRows(count: (rows: FolderQueue) => number): string[] {
  return (configStore.config?.folders ?? []).map((folder) => folder.id).filter((id) => count(queueStore.rows(id)) > 0)
}

/**
 * The issues, the status line and Home's status card, derived from the
 * stores that own the facts. A folder goes by its name
 * (`configStore.nameOf`).
 */
class IssueStore {
  issues = $derived.by((): Issue[] => {
    const list: Issue[] = []
    const damage = configStore.config?.damage
    if (damage) list.push({ kind: 'configDamaged', damage })
    if (daemonStore.mismatch) list.push({ kind: 'relaunch', mismatch: daemonStore.mismatch })
    const connection = relayStore.status
    if (connection?.status === 'error') list.push({ kind: 'account', error: connection.error })
    const unavailable = folderIdsWatching('error')
    if (unavailable.length > 0) list.push({ kind: 'foldersUnavailable', ids: unavailable })
    if (connection?.status === 'offline') {
      list.push({
        kind: 'offline',
        reason: connection.offline_reason,
        since: connection.offline_since,
        // A file too large for the plan does not go when the connection comes
        // back, so it is not among the changes waiting for it.
        waiting: queueStore.totalQueued - queueStore.counts.tooLarge,
      })
    }
    const storageFull = queueStore.storageFull
    if (storageFull > 0) list.push({ kind: 'storageFull', count: storageFull })
    // The retrying rows the storage issue does not already explain.
    const failed = queueStore.counts.retrying - storageFull
    if (failed > 0) {
      list.push({ kind: 'failed', count: failed, folders: folderIdsWithRows((rows) => rows.retrying - rows.storageFull) })
    }
    const tooLarge = queueStore.counts.tooLarge
    if (tooLarge > 0) {
      list.push({ kind: 'tooLarge', count: tooLarge, folders: folderIdsWithRows((rows) => rows.tooLarge) })
    }
    const paused = folderIdsWatching('paused')
    if (paused.length > 0) list.push({ kind: 'paused', ids: paused })
    // Every plan's: a paid account near its quota moves up or frees room
    // like a free one. A full storage already says more.
    if (billingStore.storageWarning && storageFull === 0) {
      list.push({ kind: 'storageAlmostFull', percent: Math.round(billingStore.storagePercent) })
    }
    return list
  })

  calmState = $derived.by((): CalmState => {
    const folders = configStore.config?.folders ?? []
    if (folders.length === 0) return { kind: 'noFolders' }
    switch (relayStore.status?.status) {
      case 'connected': {
        // Every listed row but the retrying and too-large ones, which are
        // issues.
        const moving = queueStore.totalQueued - queueStore.counts.retrying - queueStore.counts.tooLarge
        return moving > 0 ? { kind: 'syncing', files: moving } : { kind: 'upToDate' }
      }
      case 'connecting':
        return { kind: 'connecting' }
      default:
        return { kind: 'disconnected' }
    }
  })

  statusLine = $derived.by((): StatusLine => {
    const top = this.issues[0]
    if (top) {
      const text =
        this.issues.length > 1
          ? fillCopy(ContractCopy.statusMore, { status: issueShort(top), count: this.issues.length - 1 })
          : issueShort(top)
      return { text, tone: isErrorIssue(top) ? 'error' : 'warning' }
    }
    const calm = this.calmState
    switch (calm.kind) {
      case 'noFolders':
        return { text: ContractCopy.statusNoFolders, tone: 'quiet' }
      case 'syncing':
        return { text: syncingWords(calm.files), tone: 'busy' }
      case 'upToDate':
        return { text: ContractCopy.statusUpToDate, tone: 'fine' }
      case 'connecting':
        return { text: ContractCopy.relayPillConnecting, tone: 'busy' }
      case 'disconnected':
        return { text: ContractCopy.relayPillDisconnected, tone: 'quiet' }
    }
  })

  /**
   * The issue Home's card shows: the one the user picked from the "Also"
   * line while it lasts, else the most urgent.
   */
  focusedIssue = $derived.by((): Issue | undefined => {
    return this.issues.find((issue) => issue.kind === navStore.focusedIssue) ?? this.issues[0]
  })

  /** The other issues, ranked: the card's "Also" line. */
  otherIssues = $derived(this.issues.filter((issue) => issue.kind !== this.focusedIssue?.kind))

  /**
   * The card for the focused issue, or for the calm state when there is
   * none.
   */
  statusCard = $derived.by((): StatusCardContent => {
    const focus = this.focusedIssue
    if (focus) return issueCard(focus)
    const calm = this.calmState
    switch (calm.kind) {
      case 'noFolders':
        return card('quiet', 'folder', ContractCopy.homeNothingYetTitle, ContractCopy.homeNothingYetBody, {
          showsFacts: false,
        })
      case 'syncing':
        return card('busy', 'sync', syncingWords(calm.files), queueStore.summary, { showsProgress: true })
      case 'upToDate': {
        const count = configStore.config?.folders.length ?? 0
        return card(
          'fine',
          'check',
          ContractCopy.homeUpToDateTitle,
          count === 1 ? ContractCopy.homeUpToDateBodyOne : fillCopy(ContractCopy.homeUpToDateBodyMany, { count }),
        )
      }
      case 'connecting':
        return card('busy', 'sync', ContractCopy.relayPillConnecting, ContractCopy.homeConnectingBody)
      case 'disconnected':
        return card('quiet', 'cloud', ContractCopy.relayPillDisconnected, ContractCopy.homeDisconnectedBody)
    }
  })
}

export const issueStore = new IssueStore()
