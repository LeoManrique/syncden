// Expand/collapse model owned by a screen and shared with its `TreeView`: a set
// of opaque `nodeKey`s, seeded once when the screen's rows first arrive. It
// outlives the tree, so a reload keeps the user's expansion.
export class TreeState {
  // Raw: replaced wholesale on every change, never edited in place.
  expanded = $state.raw<Set<string>>(new Set())
  seeded = $state(false)

  // The first expansion, once: a later call changes nothing.
  seed(keys: Iterable<string>) {
    if (this.seeded) return
    this.seeded = true
    this.expanded = new Set(keys)
  }

  toggle(key: string) {
    const next = new Set(this.expanded)
    if (next.has(key)) next.delete(key)
    else next.add(key)
    this.expanded = next
  }

  // Sets the expansion set outright: every folder key (Expand All) or none
  // (Collapse All). An explicit choice counts as the seed, so one made
  // before any rows arrived is kept when they do, never overwritten.
  setExpanded(keys: Iterable<string>) {
    this.seeded = true
    this.expanded = new Set(keys)
  }
}
