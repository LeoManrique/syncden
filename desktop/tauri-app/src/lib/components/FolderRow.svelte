<script lang="ts">
  import FolderFactsLine from './FolderFactsLine.svelte'
  import FolderStateLabel from './FolderStateLabel.svelte'
  import FolderTile from './FolderTile.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import MiddleText from '@syncden/ui/components/MiddleText.svelte'
  import { client, type MenuEntry } from '../api/client'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { logWarn } from '../log'
  import { configStore, mutationTarget } from '../stores/config.svelte'
  import { folderMark, folderMarkDimsName } from '../stores/folderState'
  import { navStore } from '../stores/nav.svelte'
  import { folderName, openFolder } from '../utils/folders'
  import { platformStore } from '../stores/platform.svelte'
  import { watchStatusStore } from '../stores/watchStatus.svelte'
  import { fillCopy } from '@syncden/ui/utils/format'
  import type { FolderInfo } from '@syncden/ui/contract/types'

  // One folder as a full-width row: its tile, three lines (name, location,
  // facts), then its state, Pause or Resume, and a chevron that becomes the
  // "…" menu under the pointer. A click elsewhere opens the folder's page.
  interface Props {
    folder: FolderInfo
    faded: boolean
  }

  let { folder, faded }: Props = $props()

  let hovered = $state(false)
  let name = $derived(folderName(folder))
  let mark = $derived(folderMark(folder.id))
  let target = $derived(mutationTarget.folder(folder.id))
  let error = $derived(configStore.mutationErrors[target] ?? null)
  let busy = $derived(configStore.isBusy(target))
  let paused = $derived(watchStatusStore.statuses[folder.id]?.status === 'paused')

  function open() {
    navStore.openFolder(folder.id)
  }

  function togglePause() {
    void configStore.setPaused([folder.id], !paused)
  }

  // The folder's own actions, for the "…" and the context menu. The context
  // menu repeats Pause; the "…" sits beside the Pause button.
  function actions(includesPause: boolean): MenuEntry[] {
    const entries: MenuEntry[] = []
    if (includesPause) {
      entries.push({ text: paused ? ContractCopy.homeResume : ContractCopy.foldersPause, enabled: !busy, action: togglePause })
    }
    entries.push({ text: platformStore.openFolderLabel, action: () => openFolder(folder.id) })
    entries.push({ text: ContractCopy.folderPageTabChanges, action: () => navStore.openFolder(folder.id, 'changes') })
    entries.push({ text: ContractCopy.folderPageOptions, action: () => navStore.openFolder(folder.id, 'options') })
    return entries
  }

  function showMenu(includesPause: boolean) {
    client.popupMenu(actions(includesPause)).catch((err) => logWarn('folderRow.menu', err))
  }

  function onContextMenu(e: MouseEvent) {
    e.preventDefault()
    showMenu(true)
  }

  function onKey(e: KeyboardEvent) {
    if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
      e.preventDefault()
      open()
    }
  }
</script>

<div
  role="button"
  tabindex="0"
  aria-label={name}
  onclick={open}
  onkeydown={onKey}
  oncontextmenu={onContextMenu}
  onmouseenter={() => (hovered = true)}
  onmouseleave={() => (hovered = false)}
  class="pl-4 pr-3 py-3 flex flex-col gap-2 cursor-default transition-[background-color,opacity] outline-none focus-visible:bg-[var(--surface-hover)]"
  class:bg-[var(--surface-hover)]={hovered}
  style:opacity={faded ? 0.4 : 1}
>
  <div class="flex items-center gap-3">
    <FolderTile />
    <div class="flex-1 min-w-0 flex flex-col">
      <MiddleText
        text={name}
        tail={8}
        class="text-sm font-semibold {folderMarkDimsName(mark) ? 'text-[var(--text-secondary)]' : 'text-[var(--text-primary)]'}"
      />
      <MiddleText text={folder.path} tail={24} class="mt-[5px] text-[11px] text-[var(--text-faint)]" />
      <div class="mt-[3px]"><FolderFactsLine folderId={folder.id} /></div>
    </div>
    <div class="pl-2"><FolderStateLabel {mark} /></div>
    <div class="pl-2.5 flex items-center gap-1 shrink-0">
      <button
        type="button"
        onclick={(e) => {
          e.stopPropagation()
          togglePause()
        }}
        disabled={busy}
        class="w-6 h-6 flex items-center justify-center rounded-[var(--radius-sm)] disabled:opacity-50 {paused
          ? 'text-[var(--accent-primary)]'
          : 'text-[var(--text-secondary)]'} hover:bg-[var(--surface-border)]"
        title={fillCopy(paused ? ContractCopy.foldersResumeHelp : ContractCopy.foldersPauseHelp, { name })}
        aria-label={fillCopy(paused ? ContractCopy.foldersResumeHelp : ContractCopy.foldersPauseHelp, { name })}
      >
        <Icon name={paused ? 'play' : 'pause'} class="w-3 h-3" />
      </button>
      <span class="w-6 h-6 flex items-center justify-center">
        {#if hovered}
          <button
            type="button"
            onclick={(e) => {
              e.stopPropagation()
              showMenu(false)
            }}
            class="w-6 h-6 flex items-center justify-center rounded-[var(--radius-sm)] text-[var(--text-secondary)] hover:bg-[var(--surface-border)]"
            title={fillCopy(ContractCopy.foldersMoreHelp, { name })}
            aria-label={fillCopy(ContractCopy.foldersMoreHelp, { name })}
          >
            <Icon name="more" class="w-3.5 h-3.5" />
          </button>
        {:else}
          <Icon name="chevron-right" class="w-2.5 h-2.5 text-[var(--text-faint)]" />
        {/if}
      </span>
    </div>
  </div>
  {#if error}
    <div class="pl-[46px]"><InlineError message={error} /></div>
  {/if}
</div>
