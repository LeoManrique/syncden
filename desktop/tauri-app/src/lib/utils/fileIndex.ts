import { ContractCopy } from '@syncden/ui/contract/copy'
import { FileStatus, type FolderInfo, type TrackedFile } from '@syncden/ui/contract/types'
import { buildFileTree, treeKey, type TreeNode } from './fileTree'
import { folderName } from './folders'
import { dirname } from '@syncden/ui/utils/format'

// What a file browser shows: every folder's files (the Files page) or one
// folder's (its page's Files tab).
export type FileScope = { kind: 'all' } | { kind: 'folder'; id: string }

export const ALL_FILES: FileScope = { kind: 'all' }

export function folderScope(id: string): FileScope {
  return { kind: 'folder', id }
}

export function sameScope(a: FileScope | null, b: FileScope | null): boolean {
  if (a === null || b === null) return a === b
  return a.kind === 'all' ? b.kind === 'all' : b.kind === 'folder' && a.id === b.id
}

export function scopeContains(scope: FileScope, folderId: string): boolean {
  return scope.kind === 'all' || scope.id === folderId
}

// The daemon's `?folder=`: empty asks for every folder.
export function scopeFolderQuery(scope: FileScope): string {
  return scope.kind === 'all' ? '' : scope.id
}

// A file among every folder's: its folder and its path inside it. Two folders
// can hold the same path, so neither one alone names a file.
export interface FileRef {
  folderId: string
  path: string
}

export function fileRefOf(file: TrackedFile): FileRef {
  return { folderId: file.sync_folder, path: file.relative_path }
}

export function sameFileRef(a: FileRef | null, b: FileRef | null): boolean {
  if (a === null || b === null) return a === b
  return a.folderId === b.folderId && a.path === b.path
}

// A ref as a map key, JSON-encoded so no path character can collide with
// the separator.
export function fileRefKey(ref: FileRef): string {
  return JSON.stringify([ref.folderId, ref.path])
}

// The tree keys of the directories the file sits in, outermost first: what
// opens to show it.
export function directoryKeys(ref: FileRef): string[] {
  const keys: string[] = []
  let directory = ''
  for (const segment of dirname(ref.path).split('/').filter(Boolean)) {
    directory = directory ? `${directory}/${segment}` : segment
    keys.push(treeKey(ref.folderId, directory))
  }
  return keys
}

// Which files a browser lists.
export type FileFilter = 'all' | 'pending' | 'errors'

export const fileFilters: { filter: FileFilter; title: string }[] = [
  { filter: 'all', title: ContractCopy.filesFilterAll },
  { filter: 'pending', title: ContractCopy.filesFilterPending },
  { filter: 'errors', title: ContractCopy.filesFilterErrors },
]

// Pending is what waits or moves, a delete not yet announced included;
// Errors is what keeps failing or is too large for the plan. Ignored and
// synced files are only under All. Exhaustive, so a new daemon status is a
// type error here.
export function filterMatches(filter: FileFilter, status: FileStatus): boolean {
  if (filter === 'all') return true
  switch (status) {
    case FileStatus.Pending:
    case FileStatus.PendingDelete:
    case FileStatus.Uploading:
    case FileStatus.Downloading:
      return filter === 'pending'
    case FileStatus.ErrorUpload:
    case FileStatus.ErrorDownload:
    case FileStatus.ErrorSave:
      return filter === 'errors'
    case FileStatus.Synced:
    case FileStatus.Ignored:
      return false
  }
}

// A browser's rows, indexed once per change of them rather than once per
// render: each folder's tree, the files without their directories, each
// file by its folder and path, and how many files each filter matches in
// each folder.
export class FileIndex {
  // Each folder's tree, by the folder's id.
  readonly trees: ReadonlyMap<string, TreeNode<TrackedFile>>
  // The files, directories left out: what the list, the search, the counts
  // and the inspector cover.
  readonly leaves: TrackedFile[]
  readonly #byRef = new Map<string, TrackedFile>()
  readonly #counts = new Map<string, Map<FileFilter, number>>()

  constructor(rows: TrackedFile[]) {
    const roots = buildFileTree(rows, {
      pathFor: (file) => file.relative_path,
      folderFor: (file) => file.sync_folder,
      isDirectoryFor: (file) => file.is_directory ?? false,
    })
    this.trees = new Map(roots.map((root) => [root.syncFolder, root]))
    this.leaves = rows.filter((file) => !(file.is_directory ?? false))
    for (const file of this.leaves) {
      const key = fileRefKey(fileRefOf(file))
      if (!this.#byRef.has(key)) this.#byRef.set(key, file)
      let counts = this.#counts.get(file.sync_folder)
      if (!counts) {
        counts = new Map()
        this.#counts.set(file.sync_folder, counts)
      }
      for (const { filter } of fileFilters) {
        if (filterMatches(filter, file.status)) counts.set(filter, (counts.get(filter) ?? 0) + 1)
      }
    }
  }

  file(ref: FileRef): TrackedFile | undefined {
    return this.#byRef.get(fileRefKey(ref))
  }

  // How many files `filter` matches in `folderId`, or in every folder for
  // null.
  count(filter: FileFilter, folderId: string | null = null): number {
    if (folderId !== null) return this.#counts.get(folderId)?.get(filter) ?? 0
    let total = 0
    for (const counts of this.#counts.values()) total += counts.get(filter) ?? 0
    return total
  }

  // The Files page's groups: one per folder, in `folders`' order and under
  // the folder's name, its rows' tree inside. A folder with no rows yet gets
  // an empty group.
  groups(folders: FolderInfo[]): TreeNode<TrackedFile>[] {
    return folders.map((folder) => ({
      name: folderName(folder),
      path: '',
      isFolder: true,
      children: this.trees.get(folder.id)?.children ?? [],
      syncFolder: folder.id,
    }))
  }
}
