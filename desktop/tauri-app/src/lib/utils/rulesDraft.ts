import type { FolderMode } from '@syncden/ui/contract/types'
import type { FolderRules } from '../stores/config.svelte'
import { joinedPatterns, patternLines, patternsIn, samePatterns } from './patternText'

// The user's edits over saved rules, a part each, null until that control
// is touched: a null part shows the saved value, which then follows every
// change pushed from another device. A folder page's `PatternEditor` edits
// a folder's rules with it, and the Add folder sheet a joined folder's
// stored rules.
export interface RulesDraft {
  mode: FolderMode | null
  include: string | null
  patterns: string | null
}

// A draft with no edit.
export function untouchedDraft(): RulesDraft {
  return { mode: null, include: null, patterns: null }
}

// Two drafts hold the same edits.
export function sameDraft(a: RulesDraft, b: RulesDraft): boolean {
  return a.mode === b.mode && a.include === b.include && a.patterns === b.patterns
}

// The mode on screen: the draft's, else the saved one.
export function draftMode(draft: RulesDraft, saved: FolderRules): FolderMode {
  return draft.mode ?? saved.mode
}

// The include area's text: its draft, else the saved list.
export function draftInclude(draft: RulesDraft, saved: FolderRules): string {
  return draft.include ?? joinedPatterns(saved.include)
}

// The skip area's text: its draft, else the saved list.
export function draftPatterns(draft: RulesDraft, saved: FolderRules): string {
  return draft.patterns ?? joinedPatterns(saved.patterns)
}

// Some part differs from the saved rules, the lists compared as the daemon
// keeps them (blank lines dropped).
export function draftIsDirty(draft: RulesDraft, saved: FolderRules): boolean {
  return (
    (draft.mode !== null && draft.mode !== saved.mode) ||
    (draft.include !== null && !samePatterns(patternsIn(draft.include), saved.include)) ||
    (draft.patterns !== null && !samePatterns(patternsIn(draft.patterns), saved.patterns))
  )
}

// The draft once the saved rules moved from `before` to `after`: each part
// that moved drops onto `after` when its draft has no edit of its own (it
// still reads as `before`). A part that did not move keeps its draft as
// typed, blank lines included: a config re-read hands over new arrays for
// the same lists, and a draft of blank lines only is the user mid-typing.
export function followSaved(draft: RulesDraft, before: FolderRules, after: FolderRules): RulesDraft {
  return {
    mode: after.mode !== before.mode && draft.mode === before.mode ? null : draft.mode,
    include: followsMove(draft.include, before.include, after.include) ? null : draft.include,
    patterns: followsMove(draft.patterns, before.patterns, after.patterns) ? null : draft.patterns,
  }
}

// A text draft the user never edited away from the list it replaced.
function followsMove(draft: string | null, before: string[], after: string[]): boolean {
  return draft !== null && !samePatterns(before, after) && samePatterns(patternsIn(draft), before)
}

// The draft typed while the stored rules were unknown, once they load as
// `saved`: each typed list joins the saved one, so the area shows what an add
// would have joined, and a typed mode stays.
export function joinTyped(draft: RulesDraft, saved: FolderRules): RulesDraft {
  return {
    mode: draft.mode,
    include: typedOnto(draft.include, saved.include),
    patterns: typedOnto(draft.patterns, saved.patterns),
  }
}

// A typed list over `saved`, or no edit when nothing was typed.
function typedOnto(typed: string | null, saved: string[]): string | null {
  if (typed === null || patternsIn(typed).length === 0) return null
  return saved.length === 0 ? typed : `${joinedPatterns(saved)}\n${typed}`
}

// What a save sends: the drafted parts over the saved ones, every line of an
// edited area kept, so the daemon's "line N" names the line on screen.
export function rulesOver(draft: RulesDraft, saved: FolderRules): FolderRules {
  return {
    mode: draftMode(draft, saved),
    include: draft.include !== null ? patternLines(draft.include) : saved.include,
    patterns: draft.patterns !== null ? patternLines(draft.patterns) : saved.patterns,
  }
}
