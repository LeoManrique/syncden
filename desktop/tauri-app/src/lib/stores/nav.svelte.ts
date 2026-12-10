import type { IconName } from '@syncden/ui/components/icons'
import { ContractCopy } from '@syncden/ui/contract/copy'
import type { FileRef } from '../utils/fileIndex'

/**
 * The pages of the main shell.
 * Home, Files and Activity are the sidebar's places; Account is the account
 * row and Settings the gear (⌘, / Ctrl+,). Sync details and a folder's page
 * are pushed over another page.
 */
export type Page =
  | 'home'
  | 'files'
  | 'activity'
  | 'account'
  | 'settings'
  | 'syncDetails'
  // A folder's page, by the folder's id (`folderPage`, `folderOf`).
  | `folder:${string}`

type FixedPage = Exclude<Page, `folder:${string}`>

const FOLDER_PAGE_PREFIX = 'folder:'

/** The page of the folder `id`. */
export function folderPage(id: string): Page {
  return `${FOLDER_PAGE_PREFIX}${id}`
}

/** The folder a page shows, or null for every other page. */
export function folderOf(page: Page): string | null {
  return page.startsWith(FOLDER_PAGE_PREFIX) ? page.slice(FOLDER_PAGE_PREFIX.length) : null
}

const fixedTitle: Record<FixedPage, string> = {
  home: ContractCopy.shellPageHome,
  files: ContractCopy.shellPageFiles,
  activity: ContractCopy.shellPageActivity,
  account: ContractCopy.shellPageAccount,
  settings: ContractCopy.shellPageSettings,
  syncDetails: ContractCopy.shellPageSyncDetails,
}

const fixedIcon: Record<FixedPage, IconName> = {
  home: 'home',
  files: 'file',
  activity: 'activity',
  account: 'account',
  settings: 'settings',
  syncDetails: 'sync',
}

/**
 * The page's name. A folder's page goes by its folder's name, which only
 * the config knows, so it says the id here.
 */
export function pageTitle(page: Page): string {
  return folderOf(page) ?? fixedTitle[page as FixedPage]
}

export function pageIcon(page: Page): IconName {
  return folderOf(page) === null ? fixedIcon[page as FixedPage] : 'folder'
}

/** A page only ever opened over another, never a sidebar place. */
function isPushed(page: Page): boolean {
  return page === 'syncDetails' || folderOf(page) !== null
}

/** A folder page's tabs. */
export type FolderTab = 'files' | 'changes' | 'options'

export const folderTabs: { tab: FolderTab; title: string }[] = [
  { tab: 'files', title: ContractCopy.folderPageTabFiles },
  { tab: 'changes', title: ContractCopy.folderPageTabChanges },
  { tab: 'options', title: ContractCopy.folderPageTabOptions },
]

/**
 * A modal over the shell: Add folder, with the id of a folder another device
 * syncs when it joins one.
 */
export type Sheet = { kind: 'addFolder'; joining: string | null }

/**
 * The sheet on screen and its serial number: each presentation is a new
 * one, so a request started by a sheet the user closed can tell it is gone
 * even when the same kind of sheet is open again.
 */
export interface PresentedSheet {
  id: number
  sheet: Sheet
}

/** Where the user is in the main shell. Changing page issues no daemon call. */
class NavStore {
  /** The pages above Home, the last one showing; empty means Home. */
  stack = $state<Page[]>([])
  /**
   * The issue Home's status card shows, by its kind, when the user picked
   * one from its "Also" line; null means the most urgent.
   */
  focusedIssue = $state<string | null>(null)
  /** The sheet over the shell, if any. */
  sheet = $state<PresentedSheet | null>(null)
  #sheetSerial = 0
  /**
   * The open folder page's tab. Set by every opening, so a page always
   * starts on the tab it was opened for.
   */
  folderTab = $state<FolderTab>('files')
  /**
   * The file picked in the browser on screen: the Files page's, or the open
   * folder page's Files tab's.
   */
  selectedFile = $state.raw<FileRef | null>(null)

  page = $derived<Page>(this.stack[this.stack.length - 1] ?? 'home')

  /**
   * The sidebar place the current page belongs to: Home under a page
   * pushed over it.
   */
  section = $derived<Page>(this.stack.length > 0 && !isPushed(this.stack[0]) ? this.stack[0] : 'home')

  /** The page under the current one, for the back link. */
  parent = $derived<Page>(this.stack[this.stack.length - 2] ?? 'home')

  /**
   * Jumps to a top-level place. A picked issue or file does not outlive
   * the visit, and no sheet stays over a page it was not opened on, so
   * sign-out and leaving Home drop them all.
   */
  go(page: Page) {
    this.stack = page === 'home' ? [] : [page]
    this.focusedIssue = null
    this.selectedFile = null
    this.sheet = null
  }

  /** Opens `page` over the current one. */
  push(page: Page) {
    this.stack = [...this.stack, page]
  }

  /**
   * Opens a folder's page on `tab`, with nothing picked in its Files tab:
   * over the current page, or in place when that is the folder's page
   * already.
   */
  openFolder(id: string, tab: FolderTab = 'files') {
    this.folderTab = tab
    this.selectedFile = null
    if (this.page !== folderPage(id)) this.push(folderPage(id))
  }

  /**
   * "Show in Files" and "Show file": `file` picked in the browser of the
   * scope the link comes from. On its folder's page, the folder's Files
   * tab; anywhere else (Activity, Sync details), the Files page.
   */
  showFile(file: FileRef) {
    if (this.page === folderPage(file.folderId)) {
      this.folderTab = 'files'
      this.selectedFile = file
    } else {
      this.go('files')
      this.selectedFile = file
    }
  }

  /** The back link. */
  pop() {
    this.stack = this.stack.slice(0, -1)
  }

  /**
   * Drops every page of a folder the config no longer lists, and a file
   * picked in one.
   */
  forgetFolders(except: ReadonlySet<string>) {
    const kept = this.stack.filter((page) => {
      const id = folderOf(page)
      return id === null || except.has(id)
    })
    if (kept.length !== this.stack.length) this.stack = kept
    if (this.selectedFile !== null && !except.has(this.selectedFile.folderId)) this.selectedFile = null
  }

  /** The gear and the shortcut: Settings, or back to Home from Settings. */
  toggleSettings() {
    this.go(this.section === 'settings' ? 'home' : 'settings')
  }

  /** Opens `sheet` over the shell, in place of any other. */
  present(sheet: Sheet) {
    this.#sheetSerial += 1
    this.sheet = { id: this.#sheetSerial, sheet }
  }

  dismissSheet() {
    this.sheet = null
  }
}

export const navStore = new NavStore()
