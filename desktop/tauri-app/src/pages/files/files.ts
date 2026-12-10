import { client } from '../../lib/api/client'
import type { TrackedFile } from '@syncden/ui/contract/types'
import { inspectorLocation, folderLocation } from '../../lib/components/inspector'
import { configStore } from '../../lib/stores/config.svelte'
import type { FileRef, FileScope } from '../../lib/utils/fileIndex'
import { dirname } from '@syncden/ui/utils/format'
import { logWarn } from '../../lib/log'

// Shows a file in the file manager: a double-click on its row and the
// inspector's button. A refusal is logged, not shown.
export function revealFile(file: TrackedFile) {
  client
    .openFileInExplorer(file.sync_folder, file.relative_path)
    .catch((err) => logWarn('files.reveal', err))
}

// Where a file sits, as its list row and its inspector say it: the folder's
// name, then the directory inside it, on the Files page; only the directory
// on a folder's own page.
export function fileLocation(file: FileRef, scope: FileScope): string {
  return scope.kind === 'all'
    ? folderLocation(configStore.nameOf(file.folderId), dirname(file.path))
    : inspectorLocation(file.path)
}
