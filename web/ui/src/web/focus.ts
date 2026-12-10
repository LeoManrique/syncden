// Where focus goes when the page under it changes: the page's heading, so
// keyboard and screen reader users start on the page, not on the frame.

/** Moves focus to the page's heading. */
export function focusPageHeading(): void {
  document.querySelector<HTMLElement>('main h1')?.focus()
}

/** Moves focus to the page's heading when what had it left the page. */
export function refocusIfLost(): void {
  if (document.activeElement === null || document.activeElement === document.body) focusPageHeading()
}
