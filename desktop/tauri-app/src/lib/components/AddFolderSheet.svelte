<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import FolderRulesFields from './FolderRulesFields.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import PatternHelpButton from './PatternHelpButton.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import { client } from '../api/client'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { FolderMode } from '@syncden/ui/contract/types'
  import { logWarn } from '../log'
  import { configStore, mutationTarget, type FolderRules } from '../stores/config.svelte'
  import { devicesStore } from '../stores/devices.svelte'
  import { navStore } from '../stores/nav.svelte'
  import { fillCopy, joinNames } from '@syncden/ui/utils/format'
  import { includeNamesSomething, patternLines, patternsIn } from '../utils/patternText'
  import {
    draftInclude,
    draftIsDirty,
    draftMode,
    draftPatterns,
    followSaved,
    joinTyped,
    rulesOver,
    untouchedDraft,
  } from '../utils/rulesDraft'
  import { slugifyFolderId } from '../utils/slugify'

  // The Add folder sheet: picks a local folder, proposes its ID from its name,
  // and adds it with the rules staged here. With `joining` (a folder another
  // device syncs) the ID is fixed and the rules start as the stored ones. The
  // sheet closes, and the folder's page opens, only once the add succeeds.
  interface Props {
    // The presentation this sheet is, so a reply that lands after the user
    // closed it acts on nothing.
    presentation: number
    joining: string | null
  }

  let { presentation, joining }: Props = $props()

  // One sheet per presentation (`SheetHost` keys it), so the folder it
  // joins is read once.
  const joiningId = untrack(() => joining)

  let sheet: SheetContainer | undefined = $state()
  let path = $state('')
  let id = $state(joiningId ?? '')
  // The user typed an ID: the path stops proposing one.
  let idEdited = $state(joiningId !== null)
  let name = $state('')
  // The joined folder's stored rules as the sheet knows them: loading,
  // known, or unknown (the daemon never learned them); null for a new
  // folder, which has none.
  type StoredRules = { state: 'loading' } | { state: 'known'; rules: FolderRules } | { state: 'unknown' }
  let stored = $state<StoredRules | null>(joiningId === null ? null : { state: 'loading' })
  // The reads of `stored` started so far, and the newest of them whose rules
  // were applied: rules older than those are dropped.
  let reads = 0
  let applied = 0
  const noRules: FolderRules = { mode: FolderMode.Except, include: [], patterns: [] }
  // The rules the draft edits: the joined folder's once known, else none.
  let base = $derived(stored?.state === 'known' ? stored.rules : noRules)
  // The user's edits over `base`: the mode and its two lists, each one
  // pattern per line. The disclosure counts the list the mode leads with.
  let draft = $state(untouchedDraft())
  let mode = $derived(draftMode(draft, base))
  let includeText = $derived(draftInclude(draft, base))
  let patternText = $derived(draftPatterns(draft, base))
  // The user changed the joined folder's stored rules: the add replaces them
  // on every device.
  let replacesStored = $derived(stored?.state === 'known' && draftIsDirty(draft, base))
  // Under the rules while they are not known.
  let note = $derived(
    stored?.state === 'loading'
      ? ContractCopy.addFolderRulesLoading
      : stored?.state === 'unknown'
        ? ContractCopy.addFolderRulesUnknown
        : null,
  )
  let only = $derived(mode === FolderMode.Only)
  let patternCount = $derived(patternsIn(only ? includeText : patternText).length)
  let showsPatterns = $state(false)
  // The daemon refuses Include with an include list that names nothing.
  let includeMissing = $derived(only && !includeNamesSomething(includeText))

  let busy = $derived(configStore.isBusy(mutationTarget.addForm))
  let error = $derived(configStore.mutationErrors[mutationTarget.addForm] ?? null)

  // A message left by an earlier sheet (closed while its add was out, or
  // replaced by a chip) does not belong to this one.
  onMount(() => {
    if (!busy) configStore.dismissMutationError(mutationTarget.addForm)
  })

  // Read the joined folder's stored rules when the sheet opens and on every
  // config write after.
  $effect(() => {
    void configStore.revision
    untrack(() => void readStored())
  })

  // A part the user has not touched follows a change; lines typed while the
  // rules were unknown join them once they load, so the fields show what the
  // add would join. A read that fails keeps rules already known, and leaves
  // them unknown otherwise. The section opens the first time the rules hold
  // something.
  async function readStored() {
    if (joiningId === null) return
    reads += 1
    const read = reads
    const answer = await configStore.storedRules(joiningId)
    if (!answer?.known) {
      if (stored?.state !== 'known') stored = { state: 'unknown' }
      return
    }
    if (read <= applied) return
    applied = read
    const rules: FolderRules = { mode: answer.mode, include: answer.include, patterns: answer.ignore }
    if (stored?.state === 'known') {
      draft = followSaved(draft, base, rules)
    } else {
      if (rules.mode !== FolderMode.Except || rules.include.length > 0 || rules.patterns.length > 0) {
        showsPatterns = true
      }
      draft = joinTyped(draft, rules)
    }
    stored = { state: 'known', rules }
  }

  // The trimmed ID and path are both present and the
  // rules can be saved; the name is optional.
  let canSubmit = $derived(!busy && id.trim() !== '' && path.trim() !== '' && !includeMissing)

  // The folders other devices sync and this one does not: one click
  // switches the sheet to joining one.
  let remote = $derived(devicesStore.remoteOnlyFolders(new Set(configStore.folders.map((folder) => folder.id))))

  function setPath(next: string) {
    path = next
    if (!idEdited) id = slugifyFolderId(next)
  }

  function setId(next: string) {
    id = next
    idEdited = true
  }

  // The system's folder picker; a cancel changes nothing.
  async function browse() {
    try {
      const picked = await client.openFolderDialog()
      if (picked) setPath(picked)
    } catch (err) {
      logWarn('addFolder.openFolderDialog', err)
    }
  }

  // The Enter key bypasses the disabled button, so the guard is repeated.
  // On success the config is re-read before the page opens, so the page
  // never waits on the push that lists the folder. A failure that lands
  // after this sheet closed takes its message with it.
  async function submit() {
    if (!canSubmit) return
    const folderId = id.trim()
    const replace = replacesStored
    // Edited stored rules go whole, the include list in either mode, so
    // switching back to Sync only finds it. Left as shown, nothing is joined,
    // so a change another device makes meanwhile stands. Otherwise the
    // include list goes only with Sync only.
    const rules: FolderRules = replace
      ? rulesOver(draft, base)
      : stored?.state === 'known'
        ? noRules
        : { mode, include: only ? patternLines(includeText) : [], patterns: patternLines(patternText) }
    if (!(await configStore.addFolder(folderId, path, name, rules, replace))) {
      if (navStore.sheet?.id !== presentation) configStore.dismissMutationError(mutationTarget.addForm)
      return
    }
    await configStore.refresh()
    if (navStore.sheet?.id !== presentation) return
    navStore.dismissSheet()
    navStore.openFolder(folderId)
  }

  // The dialog's `close` event: the form's message goes with the form. A
  // sheet replaced by another (a chip switching to joining) is no longer
  // the one on screen, and its close must not take the new one down.
  function onClose() {
    if (navStore.sheet?.id !== presentation) return
    configStore.dismissMutationError(mutationTarget.addForm)
    navStore.dismissSheet()
  }

  function onFieldKey(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault()
      void submit()
    }
  }
</script>

<SheetContainer
  bind:this={sheet}
  title={joiningId ? fillCopy(ContractCopy.addFolderTitleJoin, { id: joiningId }) : ContractCopy.addFolderTitle}
  subtitle={joiningId ? ContractCopy.addFolderSubtitleJoin : ContractCopy.addFolderSubtitle}
  {onClose}
>
  <div class="flex flex-col gap-1.5">
    <label for="add-folder-path" class="text-xs font-medium text-[var(--text-secondary)]">{ContractCopy.addFolderPathLabel}</label>
    <div class="flex gap-2">
      <input
        id="add-folder-path"
        type="text"
        value={path}
        oninput={(e) => setPath(e.currentTarget.value)}
        onkeydown={onFieldKey}
        placeholder={ContractCopy.addFolderPathPlaceholder}
        class="input flex-1"
      />
      <button type="button" onclick={() => void browse()} class="btn btn-secondary shrink-0">{ContractCopy.addFolderBrowse}</button>
    </div>
  </div>

  {#if joiningId}
    <div class="flex flex-col gap-1.5">
      <span class="text-xs font-medium text-[var(--text-secondary)]">{ContractCopy.addFolderIdLabel}</span>
      <p class="px-2 py-[5px] rounded-[var(--radius-sm)] bg-[var(--surface-hover)] font-mono text-[13px] text-[var(--text-secondary)] truncate select-text" title={joiningId}>
        {joiningId}
      </p>
      <p class="text-[11px] text-[var(--text-muted)]">{ContractCopy.addFolderIdHintJoin}</p>
    </div>
  {:else}
    {#if remote.length > 0}
      <div class="flex flex-col gap-1.5">
        <span class="text-xs font-medium text-[var(--text-secondary)]">{ContractCopy.addFolderOtherDevices}</span>
        <div class="flex flex-wrap gap-1.5">
          {#each remote as folder (folder.id)}
            <button
              type="button"
              onclick={() => navStore.present({ kind: 'addFolder', joining: folder.id })}
              class="px-2.5 py-1 rounded-full border border-[var(--surface-border-strong)] text-xs text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] transition-colors"
              title={fillCopy(ContractCopy.addFolderOnDevices, { names: joinNames(folder.devices.map((device) => devicesStore.name(device))) })}
            >
              {fillCopy(ContractCopy.addFolderJoinChip, { id: folder.id })}
            </button>
          {/each}
        </div>
      </div>
    {/if}
    <div class="flex flex-col gap-1.5">
      <label for="add-folder-id" class="text-xs font-medium text-[var(--text-secondary)]">{ContractCopy.addFolderIdLabel}</label>
      <input
        id="add-folder-id"
        type="text"
        value={id}
        oninput={(e) => setId(e.currentTarget.value)}
        onkeydown={onFieldKey}
        placeholder={ContractCopy.addFolderIdPlaceholder}
        class="input font-mono"
      />
      <p class="text-[11px] text-[var(--text-muted)]">{ContractCopy.addFolderIdHint}</p>
    </div>
  {/if}

  <div class="flex flex-col gap-1.5">
    <label for="add-folder-name" class="text-xs font-medium text-[var(--text-secondary)]">{ContractCopy.addFolderNameLabel}</label>
    <input
      id="add-folder-name"
      type="text"
      bind:value={name}
      onkeydown={onFieldKey}
      placeholder={ContractCopy.addFolderNamePlaceholder}
      class="input"
    />
  </div>

  <details bind:open={showsPatterns} class="group">
    <summary class="cursor-pointer select-none text-xs font-medium text-[var(--text-secondary)]">
      {#if only}
        {patternCount === 0
          ? ContractCopy.addFolderOnlyPatterns
          : fillCopy(ContractCopy.addFolderOnlyPatternsCount, { count: patternCount })}
      {:else}
        {patternCount === 0
          ? ContractCopy.addFolderPatterns
          : fillCopy(ContractCopy.addFolderPatternsCount, { count: patternCount })}
      {/if}
    </summary>
    <div class="pt-2 flex flex-col gap-2">
      <!-- Not on onFieldKey: Return breaks the line here. -->
      <FolderRulesFields
        bind:mode={() => mode, (value) => (draft.mode = value)}
        bind:include={() => includeText, (value) => (draft.include = value)}
        bind:patterns={() => patternText, (value) => (draft.patterns = value)}
        disabled={busy || stored?.state === 'loading'}
      />
      {#if note}
        <p class="text-[11px] text-[var(--text-muted)]">{note}</p>
      {/if}
      <PatternHelpButton {mode} />
    </div>
  </details>
  <!-- Add waits on the include list, so the reason stays in sight with the
       rules folded away. -->
  {#if includeMissing && !showsPatterns}
    <p class="text-[11px] text-[var(--status-warning)]">{ContractCopy.foldersIncludeEmpty}</p>
  {/if}

  {#if error}
    <InlineError message={error} />
  {/if}

  {#snippet footer()}
    <button type="button" onclick={() => sheet?.close()} class="btn btn-ghost">{ContractCopy.addFolderCancel}</button>
    <button type="button" onclick={() => void submit()} disabled={!canSubmit} class="btn btn-primary">{ContractCopy.addFolderSubmit}</button>
  {/snippet}
</SheetContainer>
