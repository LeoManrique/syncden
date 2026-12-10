<script lang="ts">
  import StatusGlyph from '@syncden/ui/components/StatusGlyph.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'

  // A failed startup step (the sync service or the first configuration load):
  // what happened, the raw reason behind Details, and a Retry that runs the
  // step again, inert while it runs.
  let {
    title,
    message,
    detail,
    onRetry,
  }: {
    title: string
    message: string
    detail: string
    onRetry: () => unknown
  } = $props()

  let busy = $state(false)

  async function retry() {
    if (busy) return
    busy = true
    try {
      await onRetry()
    } finally {
      busy = false
    }
  }
</script>

<div class="min-h-screen bg-[var(--bg-primary)] flex items-center justify-center p-4">
  <div class="card w-full p-6 flex flex-col items-center gap-3 text-center" style:max-width="{ContractLayout.centeredCardWidth}px">
    <StatusGlyph icon="alert" tone="error" />
    <h1 class="text-[15px] font-semibold text-[var(--text-primary)]">{title}</h1>
    <p class="text-[13px] text-[var(--text-muted)]">{message}</p>
    <details class="w-full text-left text-xs text-[var(--text-muted)]">
      <summary class="cursor-pointer select-none">{ContractCopy.gatesDetails}</summary>
      <pre class="mt-1 font-mono text-[11px] whitespace-pre-wrap break-words select-text">{detail}</pre>
    </details>
    <button type="button" class="btn btn-primary mt-1" onclick={retry} disabled={busy}>{ContractCopy.gatesRetry}</button>
  </div>
</div>
