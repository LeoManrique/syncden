import { ContractCopy } from '@syncden/ui/contract/copy'
import { ContractPolicy } from '@syncden/ui/contract/policy'
import { FileEventType, type FileEventInfo } from '@syncden/ui/contract/types'
import { fileCount, folderCount } from './folders'
import { basename, dirname, fillCopy } from '@syncden/ui/utils/format'

// Consecutive changes of one kind, in one folder, by one device, each within
// `activityGroupWindowMs` of the one before, shown as one sentence such as
// "Modified sg11.dat and userdata.dat". A new or deleted directory hides the
// changes inside it, and the sentence names each path once.
export interface ChangeGroup {
  // The oldest change's id: it stays while newer changes join the group, so
  // an unfolded group stays unfolded.
  id: string
  // Newest first.
  events: FileEventInfo[]
  // The events not inside a directory event of the same group.
  visible: FileEventInfo[]
  // The visible events one per `relative_path`, the newest change to each:
  // what the sentence names and counts.
  distinct: FileEventInfo[]
  // The other device that made the changes; null for this device's own.
  origin: string | null
}

// Where a list of changes sits: the Activity page (every folder, or one
// picked by its filter) or a folder page's own Changes tab.
export type ChangeListPlace = { kind: 'activity'; showsFolder: boolean } | { kind: 'folderPage' }

export function newest(group: ChangeGroup): FileEventInfo {
  return group.events[0]
}

export function isSingle(group: ChangeGroup): boolean {
  return group.events.length === 1
}

function hiddenCount(group: ChangeGroup): number {
  return group.events.length - group.visible.length
}

// What changed, each path once: "sg11.dat", "folder drafts", "a.md and b.md",
// "3 files".
export function groupObject(group: ChangeGroup): string {
  const { distinct } = group
  if (distinct.length === 1) {
    const event = distinct[0]
    const name = event.event_type === FileEventType.Renamed ? renameText(event) : basename(event.relative_path)
    return event.is_directory ? fillCopy(ContractCopy.activityFolderNamed, { name }) : name
  }
  if (distinct.length === 2 && !distinct.some((e) => e.is_directory)) {
    const [first, second] = distinct.map((e) => basename(e.relative_path)).sort()
    return fillCopy(ContractCopy.homeNamesTwo, { first, second })
  }
  if (distinct.every((e) => e.is_directory)) return folderCount(distinct.length)
  if (!distinct.some((e) => e.is_directory)) return fileCount(distinct.length)
  // Files and directories together: always two or more.
  return fillCopy(ContractCopy.activityItemCount, { count: distinct.length })
}

// The directory a lone path (a directory with what it hides included) sits
// in, '' for several paths or the top of the folder.
export function groupDirectory(group: ChangeGroup): string {
  return group.distinct.length === 1 ? dirname(group.distinct[0].relative_path) : ''
}

// The rest of the story: how much changed inside a directory, how many times
// a lone path changed, or the first names of a group the sentence only
// counts.
export function groupExtra(group: ChangeGroup): string | null {
  const { visible, distinct } = group
  if (distinct.length === 1) {
    const hidden = hiddenCount(group)
    if (hidden === 0 && visible.length === 1) return null
    if (hidden === 0) return fillCopy(ContractCopy.activityTimes, { count: visible.length })
    return hidden === 1 ? ContractCopy.activityInsideOne : fillCopy(ContractCopy.activityInside, { count: hidden })
  }
  if (distinct.length === 2 && !distinct.some((e) => e.is_directory)) return null
  const names = distinct
    .slice(0, 3)
    .map((e) => basename(e.relative_path))
    .sort()
    .join(', ')
  return distinct.length > 3 ? fillCopy(ContractCopy.activityNamesMore, { names }) : names
}

// "old → new": the names when only the name changed, the full paths for a
// move.
function renameText(event: FileEventInfo): string {
  const old = event.old_path
  if (!old) return basename(event.relative_path)
  const sameDirectory = dirname(old) === dirname(event.relative_path)
  return fillCopy(ContractCopy.activityRenamePath, {
    old: sameDirectory ? basename(old) : old,
    new: sameDirectory ? basename(event.relative_path) : event.relative_path,
  })
}

// One change's full line inside an unfolded group, and a lone change's
// tooltip.
export function pathText(event: FileEventInfo): string {
  if (event.event_type !== FileEventType.Renamed || !event.old_path) return event.relative_path
  return fillCopy(ContractCopy.activityRenamePath, { old: event.old_path, new: event.relative_path })
}

// A change counts as this device's when it names no device or names this
// one: the relay stamps this device's id on what it hands back of its own
// changes.
function originOf(event: FileEventInfo, thisDevice: string): string | null {
  const device = event.from_device
  return device && device !== thisDevice ? device : null
}

// A change's time; one the daemon sent unreadable sorts as now.
export function timeOf(event: FileEventInfo): number {
  const time = new Date(event.created_at).getTime()
  return Number.isNaN(time) ? Date.now() : time
}

function makeGroup(events: FileEventInfo[], origin: string | null): ChangeGroup {
  const directories = events.filter((e) => e.is_directory)
  const visible = events.filter(
    (event) => !directories.some((d) => d.event_id !== event.event_id && event.relative_path.startsWith(`${d.relative_path}/`)),
  )
  const seen = new Set<string>()
  const distinct = visible.filter((e) => {
    if (seen.has(e.relative_path)) return false
    seen.add(e.relative_path)
    return true
  })
  return { id: events[events.length - 1].event_id, events, visible, distinct, origin }
}

// `events` (newest first) as groups, newest first.
export function groupChanges(events: FileEventInfo[], thisDevice: string): ChangeGroup[] {
  const result: ChangeGroup[] = []
  let current: FileEventInfo[] = []
  let currentOrigin: string | null = null
  for (const event of events) {
    const origin = originOf(event, thisDevice)
    const first = current[0]
    const last = current[current.length - 1]
    if (
      first &&
      first.sync_folder === event.sync_folder &&
      currentOrigin === origin &&
      first.event_type === event.event_type &&
      Math.abs(timeOf(last) - timeOf(event)) <= ContractPolicy.activityGroupWindowMs
    ) {
      current.push(event)
    } else {
      if (current.length > 0) result.push(makeGroup(current, currentOrigin))
      current = [event]
      currentOrigin = origin
    }
  }
  if (current.length > 0) result.push(makeGroup(current, currentOrigin))
  return result
}

function sameDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()
}

// The groups under their day's heading: "Today", "Yesterday", then the date
// ("Monday, Sep 28").
export function groupDays(groups: ChangeGroup[], now: number): { title: string; groups: ChangeGroup[] }[] {
  const today = new Date(now)
  const yesterday = new Date(now)
  yesterday.setDate(yesterday.getDate() - 1)
  const result: { title: string; groups: ChangeGroup[] }[] = []
  for (const group of groups) {
    const day = new Date(timeOf(newest(group)))
    const title = sameDay(day, today)
      ? ContractCopy.activityToday
      : sameDay(day, yesterday)
        ? ContractCopy.activityYesterday
        : day.toLocaleDateString(undefined, { weekday: 'long', month: 'short', day: 'numeric' })
    const last = result[result.length - 1]
    if (last?.title === title) last.groups.push(group)
    else result.push({ title, groups: [group] })
  }
  return result
}
