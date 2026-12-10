// How a status reads, and its colours: an error or a warning that needs the
// person; `busy` while something is under way (a spinner instead of a mark);
// `fine` when all is well; `quiet` with nothing to judge.
export type StatusTone = 'error' | 'warning' | 'busy' | 'fine' | 'quiet'

// A tone's colour: a status line's dot or spinner, a status card's glyph and
// border.
export const toneColor: Record<StatusTone, string> = {
  error: 'var(--status-error)',
  warning: 'var(--status-warning)',
  busy: 'var(--accent-primary)',
  fine: 'var(--status-success)',
  quiet: 'var(--text-muted)',
}

// A status card's glyph disc behind the mark.
export const toneBackground: Record<StatusTone, string> = {
  error: 'var(--status-error-bg)',
  warning: 'var(--status-warning-bg)',
  busy: 'var(--accent-subtle)',
  fine: 'var(--status-success-bg)',
  quiet: 'var(--surface-hover)',
}
