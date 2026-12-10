// The tree builder behind the file browsers: the input shape provides its own
// pathFor/folderFor accessors.

export interface TreeNode<T> {
  name: string
  // "/"-joined from the root; '' for the root itself.
  path: string
  isFolder: boolean
  // In the order they show: folders first, then by name.
  children: TreeNode<T>[]
  file?: T
  syncFolder: string
}

export interface TreeAccessors<T> {
  pathFor: (item: T) => string
  folderFor: (item: T) => string
  // Marks an item as a directory, so its row resolves to the folder node for
  // its path rather than a leaf. Omit it only for an input without directories.
  isDirectoryFor?: (item: T) => boolean
}

// The expansion and identity key of a tree node, `<syncFolder>:<path>`. A
// root's path is '' and a child's is never empty, so keys cannot collide.
export function treeKey(folder: string, path: string): string {
  return `${folder}:${path}`
}

export function nodeKey<T>(node: TreeNode<T>): string {
  return treeKey(node.syncFolder, node.path)
}

// Builds a folder tree grouped by sync folder, then by path segments. Roots
// and children sort by `byName`, folders first among children, once, here.
export function buildFileTree<T>(items: T[], acc: TreeAccessors<T>): TreeNode<T>[] {
  const roots = new Map<string, TreeNode<T>>()
  // Each node's children by name while the tree is built.
  const index = new Map<TreeNode<T>, Map<string, TreeNode<T>>>()
  const childrenOf = (node: TreeNode<T>): Map<string, TreeNode<T>> => {
    let children = index.get(node)
    if (!children) {
      children = new Map()
      index.set(node, children)
    }
    return children
  }

  for (const item of items) {
    const folder = acc.folderFor(item)
    let root = roots.get(folder)
    if (!root) {
      root = { name: folder, path: '', isFolder: true, children: [], syncFolder: folder }
      roots.set(folder, root)
    }
    // Wire paths are "/"-joined; a "\\" is part of a name on macOS and Linux.
    const parts = acc.pathFor(item).split('/').filter(Boolean)
    const isDirectory = acc.isDirectoryFor?.(item) ?? false
    let current = root
    for (let i = 0; i < parts.length; i++) {
      const part = parts[i]
      const isLeaf = i === parts.length - 1
      // Every segment but the last is a folder; the last is a folder iff this row is a directory.
      const isFolder = !isLeaf || isDirectory
      const siblings = childrenOf(current)
      let node = siblings.get(part)
      if (!node) {
        node = {
          name: part,
          path: parts.slice(0, i + 1).join('/'),
          isFolder,
          children: [],
          file: isLeaf && !isDirectory ? item : undefined,
          syncFolder: folder,
        }
        siblings.set(part, node)
      } else if (isFolder) {
        // A directory row confirms a folder synthesized from its children (or vice versa).
        node.isFolder = true
      }
      if (isLeaf && isDirectory) node.file = item // carry the directory's own tracked metadata
      current = node
    }
  }

  for (const [node, children] of index) node.children = Array.from(children.values()).sort(byFolderThenName)
  return Array.from(roots.values()).sort(byName)
}

// The name order of roots and children: the runtime locale's collation
// (`localeCompare()` with no options), ties broken on UTF-16 code units so
// the sort is deterministic.
function byName<T>(a: TreeNode<T>, b: TreeNode<T>): number {
  const order = a.name.localeCompare(b.name)
  if (order !== 0) return order
  return a.name < b.name ? -1 : a.name > b.name ? 1 : 0
}

function byFolderThenName<T>(a: TreeNode<T>, b: TreeNode<T>): number {
  if (a.isFolder !== b.isFolder) return a.isFolder ? -1 : 1
  return byName(a, b)
}

// Every folder key, recursively (the Expand All set).
export function allFolderKeys<T>(roots: Iterable<TreeNode<T>>): Set<string> {
  const out = new Set<string>()
  const walk = (n: TreeNode<T>) => {
    if (n.isFolder) {
      out.add(nodeKey(n))
      n.children.forEach(walk)
    }
  }
  for (const root of roots) walk(root)
  return out
}
