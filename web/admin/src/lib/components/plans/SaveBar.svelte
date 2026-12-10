<script lang="ts">
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import type { FieldChange } from '../../plans.ts'

  // The bar a plan's unsaved changes bring up, held at the bottom of the
  // window: each change from its saved value to the new one, Discard and
  // Save.
  interface Props {
    changes: FieldChange[]
    saving: boolean
    error: string | null
    onDiscard: () => void
    onSave: () => void
  }

  let { changes, saving, error, onDiscard, onSave }: Props = $props()
</script>

<div
  class="sticky bottom-4 z-10 card p-4 flex flex-col gap-3 shadow-[var(--shadow-lg)] border-[var(--surface-border-strong)]"
  role="region"
  aria-label="Unsaved changes"
>
  <ul class="flex flex-col gap-1 text-[12px]">
    {#each changes as change (change.key)}
      <li class="flex flex-wrap gap-x-1.5 min-w-0">
        <span class="text-[var(--text-muted)]">{change.label}:</span>
        <span class="text-[var(--text-secondary)] line-through [overflow-wrap:anywhere]">{change.from}</span>
        <span class="text-[var(--text-muted)]" aria-label="to">→</span>
        <span class="text-[var(--text-primary)] font-medium [overflow-wrap:anywhere]">{change.to}</span>
      </li>
    {/each}
  </ul>
  {#if error}
    <InlineError message={error} />
  {/if}
  <div class="flex justify-end gap-2">
    <button type="button" class="btn btn-ghost" disabled={saving} onclick={onDiscard}>Discard</button>
    <button type="button" class="btn btn-primary" disabled={saving} onclick={onSave}>{saving ? 'Saving…' : 'Save changes'}</button>
  </div>
</div>
