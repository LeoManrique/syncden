import { SvelteSet } from 'svelte/reactivity'
import { client, ERR_REQUEST_TIMED_OUT, userDetail } from '../api/client'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { isFileEventInfo, payloadFolderId } from '../api/shape'
import { logError, logWarn } from '../log'
import { ReloadChain } from './reloadChain'
import { sameByKey } from '@syncden/ui/utils/equality'
import { basename, fillCopy } from '@syncden/ui/utils/format'
import type { RemoteFileStateInfo, TrackedFile } from '@syncden/ui/contract/types'
import { FileIndex, fileRefKey, sameScope, scopeContains, scopeFolderQuery, type FileRef, type FileScope } from '../utils/fileIndex'

// The row identity for the diff guard: every field a browser renders or
// branches on, JSON-encoded so no path character can collide with the
// separator.
function trackedFileKey(file: TrackedFile): string {
  return JSON.stringify([
    file.id,
    file.sync_folder,
    file.relative_path,
    file.status,
    file.fail_reason ?? null,
    file.fail_detail ?? null,
    file.file_size,
    file.last_modified,
    file.is_directory ?? false,
  ])
}

function remoteKey(state: RemoteFileStateInfo): string {
  return JSON.stringify([
    state.file_identity_id,
    state.sync_folder,
    state.remote_path,
    state.remote_hash,
    state.synced_at,
    state.status,
    state.is_directory ?? false,
  ])
}

// The delete's question, naming how many devices sync the folder; null
// (unknown) asks about every device instead.
export function deleteQuestion(name: string, devices: number | null): string {
  if (devices === null) return fillCopy(ContractCopy.filesDeleteQuestion, { name })
  if (devices <= 1) return fillCopy(ContractCopy.filesDeleteQuestionOne, { name })
  return fillCopy(ContractCopy.filesDeleteQuestionMany, { name, count: devices })
}

// A row's status moves through the queues without a file event: waiting,
// sending, settled, failing, leaving.
const QUEUE_EVENTS = [
  'upload:queued',
  'upload:started',
  'upload:completed',
  'upload:failed',
  'upload:removed',
  'download:started',
  'download:completed',
  'download:failed',
  'download:removed',
] as const

// The files of the browser on screen: the local index and what this device
// last sent or received of each file, for the browser's scope. One browser
// shows at a time; each opens the store on its scope and closes it when it
// goes. Per-file state is keyed by `fileRefKey`. Also "Delete on every device".
class FilesStore {
  // What the browser on screen shows; null while none does.
  scope = $state.raw<FileScope | null>(null)
  // Raw: replaced wholesale, never edited in place.
  files = $state.raw<TrackedFile[]>([])
  // `files` indexed, rebuilt only when they change.
  index = $derived(new FileIndex(this.files))
  // The relay-side record of each file, by `fileRefKey`. A file missing here
  // was never sent or received yet.
  remote = $state.raw<Record<string, RemoteFileStateInfo>>({})
  // Whether a read of the open scope has landed.
  loaded = $state(false)
  loading = $state(false)
  error = $state<string | null>(null)

  // One message per file, by `fileRefKey`: set by a refused delete, cleared by
  // the next attempt, by Cancel, and when the file leaves the relay-side list.
  deleteErrors = $state<Record<string, string>>({})

  // The files with a delete out, by `fileRefKey`; their button is off.
  #deleting = new SvelteSet<string>()

  // A burst of events is one round trip plus one trailing run.
  readonly #chain = new ReloadChain((silent) => this.#fetch(silent))

  isDeleting = (file: FileRef): boolean => this.#deleting.has(fileRefKey(file))

  // A browser appeared for `scope`: a first read, with nothing of another
  // scope left on screen meanwhile.
  async open(scope: FileScope): Promise<void> {
    if (!sameScope(this.scope, scope)) {
      this.scope = scope
      this.files = []
      this.remote = {}
      this.loaded = false
      this.error = null
      this.deleteErrors = {}
    }
    await this.#load(false)
  }

  // The browser went away. One of another scope that opened since keeps the
  // store.
  close(scope: FileScope) {
    if (sameScope(this.scope, scope)) this.scope = null
  }

  // The error card's Retry.
  retry(): Promise<void> {
    return this.#load(false)
  }

  // `silent` leaves the flags alone so a push-driven read updates the rows in
  // place; a foreground read shows the error card only when it fails.
  async #load(silent: boolean): Promise<void> {
    if (!silent) this.loading = true
    try {
      await this.#chain.request(silent)
    } finally {
      if (!silent) this.loading = false
    }
  }

  async #fetch(silent: boolean): Promise<void> {
    const scope = this.scope
    if (scope === null) return
    const folder = scopeFolderQuery(scope)
    try {
      const [files, confirmed] = await Promise.all([client.getTrackedFiles(folder), client.getRemoteFiles(folder)])
      // The browser moved to another scope during the round trip.
      if (!sameScope(scope, this.scope)) return
      // Diff-guarded: a read that returns what is on screen leaves the tree,
      // and its expansion, alone.
      if (!sameByKey(this.files, files, trackedFileKey)) this.files = files
      if (!sameByKey(Object.values(this.remote), confirmed.states, remoteKey)) {
        const remote: Record<string, RemoteFileStateInfo> = {}
        for (const state of confirmed.states) {
          remote[fileRefKey({ folderId: state.sync_folder, path: state.remote_path })] ??= state
        }
        this.remote = remote
        for (const key of Object.keys(this.deleteErrors)) {
          if (!(key in remote)) delete this.deleteErrors[key]
        }
      }
      this.loaded = true
      // Any success retires an earlier failure.
      this.error = null
    } catch (err) {
      logWarn(`files.refresh ${folder || 'all'}`, err)
      if (!silent && sameScope(scope, this.scope)) this.error = ContractCopy.filesLoadFailed
    }
  }

  // A push about `folder` (null when it could not be read): re-read when the
  // open scope may cover it.
  #reloadFor(folder: string | null) {
    if (folder === null || (this.scope !== null && scopeContains(this.scope, folder))) this.#reload()
  }

  // A push-driven, silent reload, skipped while no browser shows.
  #reload() {
    if (this.scope === null) return
    void this.#load(true)
  }

  // The confirmed delete: one attempt, resolving whether the daemon accepted
  // it. The file then leaves through the daemon's pushes.
  async delete(file: FileRef): Promise<boolean> {
    const key = fileRefKey(file)
    const state = this.remote[key]
    if (!this.#covers(file) || !state) return false
    if (this.#deleting.has(key)) return false
    this.#deleting.add(key)
    delete this.deleteErrors[key]
    try {
      await client.deleteRemoteFile(state.file_identity_id, file.folderId)
      return true
    } catch (err) {
      logError('files.delete', `${file.folderId}/${file.path}: ${String(err)}`)
      // The daemon may have applied the delete after the deadline: re-read.
      if (String(err) === ERR_REQUEST_TIMED_OUT) this.#reload()
      // A file that left the list or the scope meanwhile takes no message.
      if (this.#covers(file) && key in this.remote) {
        this.deleteErrors[key] = fillCopy(ContractCopy.filesDeleteFailed, {
          name: basename(file.path),
          detail: userDetail(err),
        })
      }
      return false
    } finally {
      this.#deleting.delete(key)
    }
  }

  // The user dismissed the confirm a message sits under.
  dismissDeleteError(file: FileRef) {
    delete this.deleteErrors[fileRefKey(file)]
  }

  #covers(file: FileRef): boolean {
    return this.scope !== null && scopeContains(this.scope, file.folderId)
  }

  // No baseline fetch here: a browser opens the store.
  listen() {
    // A decode miss can't be folder-filtered, so it reloads.
    client.subscribe('file:event', (event: unknown) => {
      this.#reloadFor(isFileEventInfo(event) ? event.sync_folder : null)
    })
    for (const name of QUEUE_EVENTS) {
      client.subscribe(name, (payload: unknown) => this.#reloadFor(payloadFolderId(payload)))
    }
    // An ignore edit relabels rows without touching either queue.
    client.subscribe('config:changed', () => this.#reload())
    client.subscribe('stream:resync', () => this.#reload())
  }
}

export const filesStore = new FilesStore()
