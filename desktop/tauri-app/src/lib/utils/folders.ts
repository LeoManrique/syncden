import { client } from '../api/client'
import { ContractCopy } from '@syncden/ui/contract/copy'
import { logWarn } from '../log'
import { fillCopy, formatSize } from '@syncden/ui/utils/format'
import type { FolderInfo, SyncStats } from '@syncden/ui/contract/types'

// The name a folder goes by on screen: its description, else its id.
export function folderName(folder: FolderInfo): string {
  return folder.description || folder.id
}

// "1 file", "245 files".
export function fileCount(count: number): string {
  return count === 1 ? ContractCopy.homeFileCountOne : fillCopy(ContractCopy.homeFileCount, { count })
}

// "1 folder", "4 folders".
export function folderCount(count: number): string {
  return count === 1 ? ContractCopy.homeFolderCountOne : fillCopy(ContractCopy.homeFolderCount, { count })
}

// "245 files · 268.6 MB", or "No files yet"; null until the summary lands.
// Shared by the folder rows and the folder page's header.
export function folderSizeLine(summary: SyncStats | undefined): string | null {
  if (!summary) return null
  if (summary.total_files <= 0) return ContractCopy.foldersNoFiles
  return `${fileCount(summary.total_files)} · ${formatSize(summary.total_size)}`
}

// Opens the folder itself in the file manager: the row's menus and the
// folder page's header. A refused native open is logged, not shown.
export function openFolder(folderId: string) {
  client.openFolder(folderId).catch((err) => logWarn(`openFolder ${folderId}`, err))
}
