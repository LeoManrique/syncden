import { englishFor } from '@syncden/ui/web/locale.ts'

// How the dashboard writes a day: a plan's renewal, a folder's deletion.

/**
 * A date in Unix seconds, in English words in the order of `locale`'s
 * region: "23 October 2026" in Germany, "October 23, 2026" in the US. The
 * pages are English, so the month never reads in another language.
 */
export function formatDate(seconds: number, locale: string): string {
  return new Date(seconds * 1000).toLocaleDateString(englishFor(locale), { dateStyle: 'long' })
}
