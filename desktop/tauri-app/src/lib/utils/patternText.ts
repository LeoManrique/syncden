// An ignore list's text form: one pattern per line.

// The area's text for a saved list.
export function joinedPatterns(patterns: string[]): string {
  return patterns.join('\n')
}

// Every line of the area, blank ones included: what a save sends, so the
// daemon's "line N" names the line on screen.
export function patternLines(text: string): string[] {
  return text.split(/\r\n|\r|\n/)
}

// The lines that carry a pattern, as the daemon keeps them once it drops the
// blank ones: what the area is compared and counted by.
export function patternsIn(text: string): string[] {
  return patternLines(text).filter((line) => line.trim() !== '')
}

// Two lists hold the same lines in the same order.
export function samePatterns(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((line, i) => line === b[i])
}

// An include list's text names something to sync: some line, once trimmed,
// is neither blank nor a `!` exception. The daemon refuses a "Sync only"
// list without one, so Save and Add wait for it.
export function includeNamesSomething(text: string): boolean {
  return patternLines(text).some((line) => {
    const trimmed = line.trim()
    return trimmed !== '' && !trimmed.startsWith('!')
  })
}
