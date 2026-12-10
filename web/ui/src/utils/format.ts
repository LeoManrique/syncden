import { ContractCopy } from '../contract/copy'

// A byte size in base 1024 (B, KB, MB, GB, TB), at most one decimal with a
// trailing zero dropped. Zero, NaN and a negative all read "0 B".
export function formatSize(bytes: number): string {
  if (!(bytes > 0)) return '0 B'
  const k = 1024
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(k)), sizes.length - 1)
  return parseFloat((bytes / Math.pow(k, i)).toFixed(1)) + ' ' + sizes[i]
}

// An absolute local date-time for a wire RFC 3339 string ("Sep 5, 2026,
// 2:47 PM"), or the raw string when it does not parse.
export function formatDateTime(isoString: string): string {
  const date = new Date(isoString)
  if (Number.isNaN(date.getTime())) return isoString
  return date.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })
}

// A local hour:minute for a wire RFC 3339 string ("2:47 PM"), or null when
// it does not parse.
export function formatTime(isoString: string): string | null {
  const date = new Date(isoString)
  if (Number.isNaN(date.getTime())) return null
  return date.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
}

export interface RelativeTimestamp {
  label: string
  tooltip: string
}

// A relative time ("5m ago") with the full local time as its tooltip. An
// empty or unparseable stamp yields empty strings.
export function formatTimeAgo(isoString: string, now: number = Date.now()): RelativeTimestamp {
  if (!isoString) return { label: '', tooltip: '' }
  const date = new Date(isoString)
  if (Number.isNaN(date.getTime())) return { label: '', tooltip: '' }
  const tooltip = date.toLocaleString()
  const diffSec = Math.floor((now - date.getTime()) / 1000)
  if (diffSec < 5) return { label: 'just now', tooltip }
  if (diffSec < 60) return { label: `${diffSec}s ago`, tooltip }
  const m = Math.floor(diffSec / 60)
  if (m < 60) return { label: `${m}m ago`, tooltip }
  const h = Math.floor(m / 60)
  if (h < 24) return { label: `${h}h ago`, tooltip }
  const d = Math.floor(h / 24)
  if (d < 30) return { label: `${d}d ago`, tooltip }
  return { label: date.toLocaleDateString(), tooltip }
}

// The last path component (the display name), falling back to the whole
// string. Wire paths are "/"-joined on every platform, so a "\" is part of
// a name (legal on macOS and Linux).
export function basename(path: string): string {
  return path.split('/').filter(Boolean).pop() ?? path
}

// Everything before the last "/": a file's directory in its folder, '' at
// the top.
export function dirname(path: string): string {
  const slash = path.lastIndexOf('/')
  return slash < 0 ? '' : path.slice(0, slash)
}

// A count with its noun: "1 file", "3 files". Pass `plural` for an irregular
// noun.
export function pluralize(count: number, singular: string, plural?: string): string {
  const word = count === 1 ? singular : (plural ?? `${singular}s`)
  return `${count} ${word}`
}

// A contract text with its `{name}` placeholders filled in:
// `fillCopy('{count} folders paused', { count: 2 })` is "2 folders paused".
export function fillCopy(template: string, values: Record<string, string | number>): string {
  return Object.entries(values).reduce(
    (text, [key, value]) => text.split(`{${key}}`).join(String(value)),
    template,
  )
}

// Folder names as a sentence reads them: "tesis", "tesis and notes",
// "tesis, notes and music", "tesis, notes and 2 more".
export function joinNames(names: string[]): string {
  switch (names.length) {
    case 0:
      return ''
    case 1:
      return names[0]
    case 2:
      return fillCopy(ContractCopy.homeNamesTwo, { first: names[0], second: names[1] })
    case 3:
      return fillCopy(ContractCopy.homeNamesThree, { first: names[0], second: names[1], third: names[2] })
    default:
      return fillCopy(ContractCopy.homeNamesMore, { first: names[0], second: names[1], count: names.length - 2 })
  }
}

// A plan's display name, or its id with the first letter upper-cased when
// the relay sent none.
export function planTitle(name: string, id: string): string {
  return name || id.charAt(0).toUpperCase() + id.slice(1)
}
