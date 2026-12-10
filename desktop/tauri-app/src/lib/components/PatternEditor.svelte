<script lang="ts">
  import { untrack, type Snippet } from 'svelte'
  import FolderRulesFields from './FolderRulesFields.svelte'
  import PatternHelpButton from './PatternHelpButton.svelte'
  import PatternTextArea from './PatternTextArea.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { FolderMode } from '@syncden/ui/contract/types'
  import { includeNamesSomething } from '../utils/patternText'
  import {
    draftInclude,
    draftIsDirty,
    draftMode,
    draftPatterns,
    followSaved,
    rulesOver,
    sameDraft,
    untouchedDraft,
  } from '../utils/rulesDraft'
  import type { FolderRules } from '../stores/config.svelte'

  // Saved rules as text areas, one pattern per line, with Save and Revert under
  // them. A later line wins, so each list is edited as text and saved whole:
  // the global ignore list, or a folder's mode and lists together.
  interface Props {
    patterns: string[]
    // A folder's mode and include list; the global list has neither, and
    // the editor then shows its one area.
    mode?: FolderMode
    include?: string[]
    // A save is out: Save waits.
    busy?: boolean
    // Above the areas, with the mode on screen: a folder card's title
    // follows the choice before it is saved.
    header?: Snippet<[FolderMode]>
    // Saves the rules as they are on screen; blank lines count, so the
    // daemon's "line N" names the line on screen. The drafts drop back onto
    // the saved rules once it resolves true, so refused rules stay to be
    // fixed.
    onSave: (rules: FolderRules) => Promise<boolean>
  }

  let { patterns, mode, include, busy = false, header, onSave }: Props = $props()

  let choosesMode = $derived(mode !== undefined)
  let saved = $derived<FolderRules>({ mode: mode ?? FolderMode.Except, include: include ?? [], patterns })

  // The user's choice and texts over the saved rules.
  let draft = $state(untouchedDraft())

  let shownMode = $derived(draftMode(draft, saved))
  let includeText = $derived(draftInclude(draft, saved))
  let patternsText = $derived(draftPatterns(draft, saved))

  let dirty = $derived(draftIsDirty(draft, saved))
  // The daemon refuses Include with an include list that names nothing.
  let refused = $derived(shownMode === FolderMode.Only && !includeNamesSomething(includeText))

  // A draft with no edit of its own follows a change from elsewhere.
  let previous: FolderRules | null = null
  $effect(() => {
    const now = saved
    untrack(() => {
      if (previous) draft = followSaved(draft, previous, now)
    })
    previous = now
  })

  function revert() {
    draft = untouchedDraft()
  }

  async function save() {
    if (!dirty || refused || busy) return
    const sent = { ...draft }
    const ok = await onSave(rulesOver(sent, saved))
    // An edit made while the save was out stays a draft.
    if (ok && sameDraft(draft, sent)) revert()
  }
</script>

<div class="flex flex-col min-w-0">
  {@render header?.(shownMode)}
  <div class="flex flex-col gap-2 min-w-0">
    {#if choosesMode}
      <FolderRulesFields
        bind:mode={() => shownMode, (value) => (draft.mode = value)}
        bind:include={() => includeText, (value) => (draft.include = value)}
        bind:patterns={() => patternsText, (value) => (draft.patterns = value)}
      />
    {:else}
      <PatternTextArea bind:value={() => patternsText, (value) => (draft.patterns = value)} />
    {/if}
    <div class="flex items-center gap-2">
      <PatternHelpButton mode={shownMode} />
      <span class="flex-1"></span>
      {#if dirty}
        <button type="button" onclick={revert} disabled={busy} class="btn btn-ghost">
          {ContractCopy.foldersPatternRevert}
        </button>
      {/if}
      <button type="button" onclick={() => void save()} disabled={!dirty || refused || busy} class="btn btn-secondary">
        {ContractCopy.foldersPatternSave}
      </button>
    </div>
  </div>
</div>
