import { SvelteSet } from 'svelte/reactivity'
import { client, ERR_REQUEST_TIMED_OUT, userDetail } from '../api/client'
import { isConfigResponse } from '../api/shape'
import { logError, logWarn } from '../log'
import { firstLoad } from './firstLoad'
import { folderName } from '../utils/folders'
import { FolderMode, type ConfigResponse, type FolderInfo, type FolderRulesResponse } from '@syncden/ui/contract/types'

// Where a config mutation's failure is shown, next to the control that issued
// it; each target is also its own busy flag. A folder's targets are
// `<kind>:<id>`.
type FolderTargetKind = 'folder' | 'folder-name' | 'folder-patterns' | 'folder-removal'
export type MutationTarget = 'add-form' | 'global-patterns' | `${FolderTargetKind}:${string}`

export const mutationTarget = {
  addForm: 'add-form',
  globalPatterns: 'global-patterns',
  folder: (id: string): MutationTarget => `folder:${id}`,
  folderName: (id: string): MutationTarget => `folder-name:${id}`,
  folderPatterns: (id: string): MutationTarget => `folder-patterns:${id}`,
  folderRemoval: (id: string): MutationTarget => `folder-removal:${id}`,
} as const

// The folder id a target names, or `null` for the two fixed slots. A folder
// id never holds a `:`, so the first one ends the kind.
function folderOf(target: MutationTarget): string | null {
  const colon = target.indexOf(':')
  return colon < 0 ? null : target.slice(colon + 1)
}

// The config mutations' copy: "Couldn't <do>: <detail>".
export const mutationCopy = {
  failed: (action: string, detail: string) => `Couldn't ${action}: ${detail}`,
  // An ignore list's Save; the daemon's detail names the refused line.
  savePatterns: 'save the patterns',
  // The add form's one client-side refusal.
  duplicateId: 'a folder with this id already exists',
  // Settings' start-at-login switch.
  autostart: 'change the start-at-login setting',
}

// A folder's rules as one request saves them: its mode, its include list and
// its ignore list, each list as its area's lines (blank ones included, so the
// daemon's "line N" names the line on screen).
export interface FolderRules {
  mode: FolderMode
  include: string[]
  patterns: string[]
}

class ConfigStore {
  config = $state<ConfigResponse | null>(null)
  // Counts every config write, an unchanged one included, so the Add folder
  // sheet can re-read a joined folder's rules on it.
  revision = $state(0)
  loading = $state(true)
  error = $state<string | null>(null)

  // One message per target: set by a failed mutation, cleared by the next
  // attempt, by a dismissal, or when the config no longer lists its folder.
  // A `config:changed` does not clear it.
  mutationErrors = $state<Partial<Record<MutationTarget, string>>>({})

  // The targets with a request in flight, whose controls the screen disables.
  // A `SvelteSet`: a plain `Set` under `$state` is not reactive.
  inFlight = new SvelteSet<MutationTarget>()

  // An arrow, so it keeps `this` when a screen passes it along.
  isBusy = (target: MutationTarget): boolean => this.inFlight.has(target)

  #changeObservers: (() => void)[] = []

  // The configured folders, in the config's order.
  get folders(): FolderInfo[] {
    return this.config?.folders ?? []
  }

  // Called after every config write: the stores that keep something per
  // folder follow the list.
  onChange(observer: () => void) {
    this.#changeObservers.push(observer)
  }

  // The name a folder goes by on screen; its id when the config does not
  // list it.
  nameOf(id: string): string {
    const folder = this.folders.find((f) => f.id === id)
    return folder ? folderName(folder) : id
  }

  listen() {
    // A payload this build cannot read is logged and the config re-pulled.
    client.subscribe('config:changed', (cfg: unknown) => {
      if (isConfigResponse(cfg)) {
        this.setConfig(cfg)
      } else {
        logWarn('config.config:changed payload shape', cfg)
        void this.refresh()
      }
    })
    client.subscribe('stream:resync', () => this.refresh())
  }

  // The first load, which gates the whole UI (App.svelte shows the error card
  // whenever `error` is set). Also the error card's Retry.
  async prime() {
    this.loading = true
    this.error = null
    try {
      this.setConfig(await firstLoad(() => client.getConfig()))
    } catch (err) {
      logError('config.prime', err)
      this.error = String(err)
    } finally {
      this.loading = false
    }
  }

  // A re-read that fails keeps the last-known config; it sets `error` only
  // while there is no config yet.
  async refresh() {
    try {
      this.setConfig(await client.getConfig())
      this.error = null
    } catch (err) {
      if (this.config === null) this.error = String(err)
      else logWarn('config.refresh', err)
    }
  }

  // Every config write lands here, so a message keyed by a folder the config
  // no longer lists goes with it.
  private setConfig(cfg: ConfigResponse) {
    this.config = cfg
    this.revision += 1
    this.pruneMutationErrors()
    for (const observer of this.#changeObservers) observer()
  }

  // ---- mutations ----

  // Adds the folder with its rules in one request, id and path trimmed. An id
  // the loaded list already holds is refused before any request. With
  // `replace`, the rules replace a joined folder's rules on every device.
  async addFolder(id: string, path: string, description: string, rules: FolderRules, replace: boolean): Promise<boolean> {
    const trimmedId = id.trim()
    const trimmedPath = path.trim()
    if (!this.claim(mutationTarget.addForm)) return false
    try {
      if (this.config?.folders.some((folder) => folder.id === trimmedId)) {
        this.mutationErrors[mutationTarget.addForm] = mutationCopy.failed('add folder', mutationCopy.duplicateId)
        return false
      }
      return await this.attempt(mutationTarget.addForm, 'add folder', () =>
        client.addFolder({
          id: trimmedId,
          path: trimmedPath,
          description,
          ignore: rules.patterns,
          mode: rules.mode,
          include: rules.include,
          replace,
        }),
      )
    } finally {
      this.release(mutationTarget.addForm)
    }
  }

  // A folder's stored rules, configured here or not (the Add folder
  // sheet's prefill); null when the daemon could not answer.
  async storedRules(id: string): Promise<FolderRulesResponse | null> {
    try {
      return await client.folderRules(id)
    } catch (err) {
      logWarn('config.storedRules', err)
      return null
    }
  }

  // Saves the folder's description, the name the page shows. A success
  // re-reads the config before it resolves, since the reply can beat its push.
  updateFolder(id: string, description: string): Promise<boolean> {
    return this.mutate(mutationTarget.folderName(id), 'save the name', async () => {
      await client.updateFolder(id, description)
      await this.refresh()
    })
  }

  // Re-reads on success like `updateFolder`, so the folder's page closes
  // before its Confirm could be clicked again.
  removeFolder(id: string): Promise<boolean> {
    return this.mutate(mutationTarget.folderRemoval(id), 'remove folder', async () => {
      await client.removeFolder(id)
      await this.refresh()
    })
  }

  async pauseFolder(id: string): Promise<void> {
    await this.mutate(mutationTarget.folder(id), 'pause folder', () => client.pauseFolder(id))
  }

  async resumeFolder(id: string): Promise<void> {
    await this.mutate(mutationTarget.folder(id), 'resume folder', () => client.resumeFolder(id))
  }

  // Pauses or resumes several folders at once (Pause all, Resume all); each
  // failure lands under its own row.
  async setPaused(ids: string[], paused: boolean): Promise<void> {
    await Promise.all(ids.map((id) => (paused ? this.pauseFolder(id) : this.resumeFolder(id))))
  }

  // Saves a folder's whole rules at once: its mode, include list and ignore
  // list. Re-reads on success like `updateFolder`, so the editor's drafts
  // drop onto the saved rules, never onto the old ones.
  saveFolderRules(folderId: string, rules: FolderRules): Promise<boolean> {
    return this.mutate(mutationTarget.folderPatterns(folderId), mutationCopy.savePatterns, async () => {
      await client.replaceFolderRules(folderId, rules.patterns, rules.mode, rules.include)
      await this.refresh()
    })
  }

  // The list every folder shares, one pattern per line. It has no mode and
  // no include lines.
  saveGlobalPatterns(lines: string[]): Promise<boolean> {
    return this.mutate(mutationTarget.globalPatterns, mutationCopy.savePatterns, async () => {
      await client.replaceGlobalIgnore(lines)
      await this.refresh()
    })
  }

  // The user dismissed the affordance a message sits under (a cancelled
  // delete confirm, a closed sheet): the message goes with it.
  dismissMutationError(target: MutationTarget) {
    delete this.mutationErrors[target]
  }

  // A message keyed by a folder the config no longer lists is dropped: its
  // row is gone, and a folder re-added under the same id must not inherit it.
  private pruneMutationErrors() {
    const ids = new Set((this.config?.folders ?? []).map((folder) => folder.id))
    for (const target of Object.keys(this.mutationErrors) as MutationTarget[]) {
      const id = folderOf(target)
      if (id !== null && !ids.has(id)) delete this.mutationErrors[target]
    }
  }

  // Runs one mutation for `target` and returns whether it succeeded; a failure
  // changes nothing on screen but the message.
  private async mutate(target: MutationTarget, action: string, call: () => Promise<void>): Promise<boolean> {
    if (!this.claim(target)) return false
    try {
      return await this.attempt(target, action, call)
    } finally {
      this.release(target)
    }
  }

  // Claims `target` for one mutation, marking it busy and clearing its message;
  // false while a request is already out on it. `release` ends the claim.
  private claim(target: MutationTarget): boolean {
    if (this.inFlight.has(target)) return false
    this.inFlight.add(target)
    delete this.mutationErrors[target]
    return true
  }

  private release(target: MutationTarget) {
    this.inFlight.delete(target)
  }

  // One request under a claim on `target`; a rejection is logged and shown
  // inline. A timeout re-reads the config first, since the daemon may have
  // applied the change after the deadline.
  private async attempt(
    target: MutationTarget,
    action: string,
    call: () => Promise<void>,
  ): Promise<boolean> {
    try {
      await call()
      return true
    } catch (err) {
      logError('config.mutate', `${action}: ${String(err)}`)
      if (String(err) === ERR_REQUEST_TIMED_OUT) {
        await this.refresh()
        // A folder the re-read no longer lists takes no message: its controls
        // are gone, and one re-added under its id must not inherit it.
        const id = folderOf(target)
        if (id !== null && !this.folders.some((folder) => folder.id === id)) return false
      }
      this.mutationErrors[target] = mutationCopy.failed(action, userDetail(err))
      return false
    }
  }
}

export const configStore = new ConfigStore()
