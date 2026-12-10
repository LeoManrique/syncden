import type { IconName } from '../components/icons'
import { ContractCopy } from '../contract/copy'
import { basename, dirname, pluralize } from '../utils/format'
import type { ChangeKind, RecentChange } from './types.ts'
import { deviceName } from './devices.ts'

// How a recent change reads, on Home or its folder's page: its mark, what
// happened, by which device and where.

interface ChangeStyle {
  icon: IconName
  color: string
  background: string
}

const styles: Record<ChangeKind, ChangeStyle> = {
  created: { icon: 'created', color: 'var(--status-success)', background: 'var(--status-success-bg)' },
  modified: { icon: 'modified', color: 'var(--status-warning)', background: 'var(--status-warning-bg)' },
  moved: { icon: 'renamed', color: 'var(--status-info)', background: 'var(--status-info-bg)' },
  deleted: { icon: 'deleted', color: 'var(--status-error)', background: 'var(--status-error-bg)' },
  contents_deleted: { icon: 'deleted', color: 'var(--status-error)', background: 'var(--status-error-bg)' },
}

export interface ChangeSummary extends ChangeStyle {
  /** The file or folder's name. */
  name: string
  /** What happened to it, with what a folder delete took. */
  what: string
  /** The device that did it, or null when it names none. */
  by: string | null
  /**
   * The folder it is in, then the path inside it; on its folder's page only
   * the path, or null at the top of the folder.
   */
  where: string | null
}

/** How `change` reads; `inFolder` when its folder's own page lists it. */
export function summarize(change: RecentChange, inFolder = false): ChangeSummary {
  return {
    ...styles[change.kind],
    name: basename(change.path),
    what: whatHappened(change),
    by: whoDidIt(change),
    where: whereItIs(change, inFolder),
  }
}

function whereItIs(change: RecentChange, inFolder: boolean): string | null {
  const parent = dirname(change.path)
  if (inFolder) return parent === '' ? null : parent
  return parent === '' ? change.folder_id : `${change.folder_id}/${parent}`
}

function whatHappened(change: RecentChange): string {
  switch (change.kind) {
    case 'created':
      return change.is_dir ? 'Folder created' : ContractCopy.activityCreated
    case 'modified':
      return ContractCopy.activityModified
    case 'moved':
      return ContractCopy.activityRenamed
    case 'deleted':
      return change.is_dir && change.items > 0
        ? `${ContractCopy.activityDeleted} with ${pluralize(change.items, 'item')}`
        : ContractCopy.activityDeleted
    case 'contents_deleted':
      return `${pluralize(change.items, 'item')} deleted inside`
  }
}

function whoDidIt(change: RecentChange): string | null {
  if (change.device !== null) return deviceName(change.device.name, change.device.os)
  return change.device_id === '' ? null : 'a removed device'
}
