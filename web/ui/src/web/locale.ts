// The web apps write English, so their dates are English too, in the order
// and form the reader's region uses ("3 October 2026" in Spain, "October 3,
// 2026" in the US): the browser's own locale would put a German month name
// into an English sentence.

/** `locale`'s region, or its likeliest one when it names none ("fr" → "FR"); "" when unknown. */
export function regionOf(locale: string): string {
  try {
    return new Intl.Locale(locale).maximize().region ?? ''
  } catch {
    return ''
  }
}

/** The locales to format a date for a reader of `locale` with: English in their region. */
export function englishFor(locale: string): string[] {
  const region = regionOf(locale)
  return region ? [`en-${region}`, 'en'] : ['en']
}
