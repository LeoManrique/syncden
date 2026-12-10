<script lang="ts">
  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import { ContractCopy } from '../contract/copy'
  import { ContractLayout } from '../contract/layout'

  // The frame every sheet uses: a modal native dialog the contract's
  // `sheetWidth` wide, with its title, a close button and a footer of buttons.
  // It shows while mounted and reports every dismissal through `onClose`.
  // While `busy`, only the host closes it.
  interface Props {
    title: string
    subtitle?: string
    busy?: boolean
    onClose: () => void
    children: Snippet
    footer: Snippet
  }

  let { title, subtitle, busy = false, onClose, children, footer }: Props = $props()

  // Each sheet's own, since one can open over another.
  const titleId = $props.id()

  let dialog: HTMLDialogElement | undefined = $state()

  $effect(() => {
    if (dialog && !dialog.open) dialog.showModal()
  })

  export function close() {
    dialog?.close()
  }

  // A click on the element itself is a click on its `::backdrop`, or on the
  // panel's own border ring, or the end of a drag that started inside (a
  // field's text can be selected). Only a press that began and ended
  // outside the panel dismisses.
  let pressedOutside = false

  function outsidePanel(e: MouseEvent): boolean {
    if (!dialog || e.target !== dialog) return false
    const box = dialog.getBoundingClientRect()
    return e.clientX < box.left || e.clientX > box.right || e.clientY < box.top || e.clientY > box.bottom
  }

  function onBackdropPress(e: MouseEvent) {
    pressedOutside = outsidePanel(e)
  }

  function onBackdropClick(e: MouseEvent) {
    const release = outsidePanel(e)
    if (pressedOutside && release && !busy) close()
    pressedOutside = false
  }

  // Escape asks the dialog to cancel; a busy sheet refuses.
  function onCancel(e: Event) {
    if (busy) e.preventDefault()
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby={titleId}
  onclose={onClose}
  oncancel={onCancel}
  onmousedown={onBackdropPress}
  onclick={onBackdropClick}
  class="sheet-dialog max-w-[90vw] max-h-[calc(100vh-80px)] rounded-[var(--radius-lg)] bg-[var(--bg-secondary)] border border-[var(--surface-border-strong)] shadow-[var(--shadow-lg)] overflow-hidden"
  style:width="{ContractLayout.sheetWidth}px"
>
  <div class="flex flex-col max-h-[calc(100vh-80px)]">
    <header class="shrink-0 flex items-center gap-2.5 px-4 py-3 border-b border-[var(--surface-border)]">
      <div class="flex-1 min-w-0 flex flex-col gap-0.5">
        <h2 id={titleId} class="text-[15px] font-semibold text-[var(--text-primary)] truncate">{title}</h2>
        {#if subtitle}
          <p class="text-xs text-[var(--text-muted)] truncate">{subtitle}</p>
        {/if}
      </div>
      <button
        type="button"
        onclick={close}
        disabled={busy}
        class="w-6 h-6 shrink-0 flex items-center justify-center rounded-full bg-[var(--surface-border)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
        title={ContractCopy.addFolderClose}
        aria-label={ContractCopy.addFolderClose}
      >
        <Icon name="x" class="w-2.5 h-2.5" />
      </button>
    </header>

    <div class="flex-1 min-h-0 overflow-y-auto p-4 flex flex-col gap-4">
      {@render children()}
    </div>

    <footer class="shrink-0 flex justify-end gap-2 px-4 py-3 border-t border-[var(--surface-border)]">
      {@render footer()}
    </footer>
  </div>
</dialog>
