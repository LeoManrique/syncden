<script lang="ts">
  import type { Snippet } from 'svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'

  // A form field: its label tied to the control, a hint, and what is wrong
  // with it. The control takes `id`, `describedBy` for its aria-describedby
  // (the hint and the error, while there are any) and `invalid` for its
  // aria-invalid.
  interface Props {
    label: string
    hint?: string
    error?: string
    children: Snippet<[{ id: string; describedBy: string | undefined; invalid: true | undefined }]>
  }

  let { label, hint, error, children }: Props = $props()

  const id = $props.id()
  let describedBy = $derived([hint ? `${id}-hint` : '', error ? `${id}-error` : ''].filter(Boolean).join(' ') || undefined)
</script>

<div class="flex flex-col gap-1 min-w-0">
  <label for={id} class="text-[12px] text-[var(--text-muted)]">{label}</label>
  {@render children({ id, describedBy, invalid: error ? true : undefined })}
  {#if hint}
    <p id="{id}-hint" class="text-[11px] text-[var(--text-muted)]">{hint}</p>
  {/if}
  {#if error}
    <div id="{id}-error">
      <InlineError message={error} />
    </div>
  {/if}
</div>
