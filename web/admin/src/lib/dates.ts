import { englishFor } from '@syncden/ui/web/locale.ts'

// How the console reads and writes dates. They read in English in the
// reader's regional order; a day the operator picks starts at midnight in
// their own time zone, which the pages name.

/** An instant: "3 Oct 2026, 14:02:05", or as sent when it does not parse. */
export function formatWhen(at: string, locale: string): string {
  const date = new Date(at)
  if (Number.isNaN(date.getTime())) return at
  return date.toLocaleString(englishFor(locale), { dateStyle: 'medium', timeStyle: 'medium' })
}

/** An instant's day: "3 Oct 2026", or as sent when it does not parse. */
export function formatDay(at: string, locale: string): string {
  const date = new Date(at)
  if (Number.isNaN(date.getTime())) return at
  return date.toLocaleDateString(englishFor(locale), { dateStyle: 'medium' })
}

/**
 * The local midnight a `YYYY-MM-DD` day starts at, or null when it is not a
 * real date (2026-02-30, 2026-13-01). setFullYear keeps years below 100,
 * which the Date constructor would read as 19xx.
 */
export function localMidnight(day: string): Date | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day)
  if (!match) return null
  const [year, month, date] = [Number(match[1]), Number(match[2]) - 1, Number(match[3])]
  const start = new Date(0)
  start.setFullYear(year, month, date)
  start.setHours(0, 0, 0, 0)
  const real = start.getFullYear() === year && start.getMonth() === month && start.getDate() === date
  return real ? start : null
}

/** The local `YYYY-MM-DD` day of `date`, as a date input takes it. */
export function dayOf(date: Date): string {
  const pad = (n: number, width = 2) => String(n).padStart(width, '0')
  return `${pad(date.getFullYear(), 4)}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`
}

/** The local day after `date`'s. */
export function dayAfter(date: Date): string {
  const next = new Date(date)
  next.setDate(next.getDate() + 1)
  return dayOf(next)
}

/** The reader's time zone, as an IANA name ("Europe/Madrid"). */
export function timeZone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone
}
