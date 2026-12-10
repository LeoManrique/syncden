<script lang="ts">
  import type { Snippet } from 'svelte'
  import EmptyState from '../components/EmptyState.svelte'
  import type { IconName } from '../components/icons'
  import type { LoadFailure } from './loader.svelte.ts'

  // A page's data that did not load: why, and a retry. What does not exist
  // gets no retry: `notFound` offers the way back instead. A page that gives
  // no `notFound` asks for nothing that can be missing, so a 404 there reads
  // as a failure with its retry. The relay's own message stays in the
  // console.
  interface Props {
    failure: LoadFailure
    /** What did not load, as a sentence's subject: "Your devices". */
    what: string
    onRetry: () => void
    notFound?: Snippet
    /** Why it may be missing, under "… wasn’t found". */
    notFoundDescription?: string
  }

  let { failure, what, onRetry, notFound, notFoundDescription = 'It doesn’t exist, or it was removed.' }: Props = $props()

  let reads: Record<LoadFailure, { icon: IconName; title: string; description: string }> = $derived({
    unreachable: { icon: 'cloud', title: 'Can’t reach Syncden', description: 'Check your connection, then try again.' },
    not_found: { icon: 'search', title: `${what} wasn’t found`, description: notFoundDescription },
    failed: { icon: 'alert', title: `${what} couldn’t be loaded`, description: 'Try again in a moment.' },
  })
  let shown: LoadFailure = $derived(failure === 'not_found' && !notFound ? 'failed' : failure)
  let read = $derived(reads[shown])
</script>

<div class="card" role="alert">
  <EmptyState icon={read.icon} title={read.title} description={read.description}>
    {#if shown === 'not_found'}
      {@render notFound?.()}
    {:else}
      <button type="button" class="btn btn-secondary mt-4" onclick={onRetry}>Try again</button>
    {/if}
  </EmptyState>
</div>
