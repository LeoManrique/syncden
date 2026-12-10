<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'

  // An id or other value the operator may need elsewhere (Stripe, a log
  // search): shown in full in a monospace face, with a button that copies
  // it. What the copy did is said beside the button and announced, since a
  // screen reader does not reread a button's changed label.
  interface Props {
    label: string
    value: string
  }

  let { label, value }: Props = $props()

  let outcome = $state<'copied' | 'failed' | null>(null)
  let timer: ReturnType<typeof setTimeout> | undefined

  async function copy() {
    try {
      await navigator.clipboard.writeText(value)
      outcome = 'copied'
    } catch {
      outcome = 'failed'
    }
    clearTimeout(timer)
    timer = setTimeout(() => (outcome = null), 2000)
  }
</script>

<div class="flex items-center gap-2 min-w-0">
  <dt class="w-[88px] shrink-0 text-[11px] text-[var(--text-muted)]">{label}</dt>
  <dd class="flex-1 min-w-0 flex items-center gap-2">
    <span class="flex-1 min-w-0 font-mono text-[12px] text-[var(--text-secondary)] [overflow-wrap:anywhere]">{value}</span>
    <span
      class="shrink-0 text-[11px] {outcome === 'failed' ? 'text-[var(--status-error)]' : 'text-[var(--text-muted)]'}"
      role="status"
    >
      {#if outcome === 'copied'}Copied{:else if outcome === 'failed'}Couldn’t copy{/if}
    </span>
    <button
      type="button"
      class="w-7 h-7 shrink-0 flex items-center justify-center rounded-[6px] text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] transition-colors"
      aria-label={`Copy ${label.toLowerCase()}`}
      title="Copy"
      onclick={copy}
    >
      <Icon name={outcome === 'copied' ? 'check' : 'copy'} class="w-3.5 h-3.5" />
    </button>
  </dd>
</div>
