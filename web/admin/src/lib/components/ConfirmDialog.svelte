<script lang="ts" generics="T">
  import type { Snippet } from 'svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import { refusalOf } from '../write-errors.ts'

  // A change confirmed: what it does and to whom, then the change itself.
  // While it is out the sheet stays, so its answer, an error included, is
  // seen; on success it closes and hands the answer to `onDone`.
  interface Props {
    title: string
    subtitle?: string
    /** The button that makes the change, and what it reads while it is out. */
    confirmLabel: string
    busyLabel: string
    /** The change in words, for its error: "retire the plan". */
    doing: string
    danger?: boolean
    change: () => Promise<T>
    onDone: (answer: T) => void
    onClose: () => void
    children: Snippet
  }

  let { title, subtitle, confirmLabel, busyLabel, doing, danger = false, change, onDone, onClose, children }: Props = $props()

  let sheet: SheetContainer | undefined = $state()
  let busy = $state(false)
  let error = $state<string | null>(null)

  async function confirm() {
    busy = true
    error = null
    try {
      const answer = await change()
      busy = false
      onDone(answer)
      sheet?.close()
    } catch (err) {
      busy = false
      error = refusalOf(err, doing)
    }
  }
</script>

<SheetContainer bind:this={sheet} {title} {subtitle} {busy} {onClose}>
  {@render children()}
  {#if error}
    <InlineError message={error} />
  {/if}
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" disabled={busy} onclick={() => sheet?.close()}>Cancel</button>
    <button type="button" class="btn {danger ? 'btn-danger' : 'btn-primary'}" disabled={busy} onclick={confirm}>
      {busy ? busyLabel : confirmLabel}
    </button>
  {/snippet}
</SheetContainer>
