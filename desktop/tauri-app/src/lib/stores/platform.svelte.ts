import { client } from '../api/client'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { logWarn } from '../log'

/**
 * The host OS (`darwin` / `windows` / `linux`), read once from the host.
 * Empty until the read lands, and when it failed.
 */
class PlatformStore {
  name = $state('')
  private reading: Promise<void> | null = null

  /** Reads the platform once; every caller awaits the same read. */
  load(): Promise<void> {
    this.reading ??= this.read()
    return this.reading
  }

  private async read() {
    try {
      this.name = (await client.getEnvironment()).platform
    } catch (err) {
      logWarn('platform.load', err)
    }
  }

  /** The menu item that opens a folder in this platform's file manager. */
  get openFolderLabel(): string {
    switch (this.name) {
      case 'darwin':
        return ContractCopy.foldersOpenInFinder
      case 'windows':
        return ContractCopy.foldersShowInExplorer
      default:
        return ContractCopy.foldersOpenFolder
    }
  }

  /** The button that shows a file in this platform's file manager. */
  get revealFileLabel(): string {
    switch (this.name) {
      case 'darwin':
        return ContractCopy.filesRevealInFinder
      case 'windows':
        return ContractCopy.filesShowInExplorer
      default:
        return ContractCopy.filesShowInFolder
    }
  }

  /** The Settings shortcut as this platform writes it; null while unknown. */
  get settingsShortcut(): string | null {
    if (this.name === '') return null
    return this.name === 'darwin' ? '⌘,' : 'Ctrl+,'
  }
}

export const platformStore = new PlatformStore()
