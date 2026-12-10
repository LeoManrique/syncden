<script lang="ts">
  import StatusGlyph from '../components/StatusGlyph.svelte'

  // The relay did not answer, so whether there is a session is unknown: the
  // warning mark on its tinted disc, what happened, and a retry.
  let { onRetry }: { onRetry: () => void } = $props()
</script>

<StatusGlyph icon="cloud" tone="warning" />
<h1 class="text-[15px] font-semibold text-[var(--text-primary)]">Can’t reach Syncden</h1>
<p class="text-[13px] text-[var(--text-muted)]">Check your connection, then try again.</p>
<button type="button" class="btn btn-secondary" onclick={onRetry}>Try again</button>
