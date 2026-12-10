<script lang="ts" generics="Q, T, C">
  import type { Snippet } from 'svelte'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import type { IconName } from '@syncden/ui/components/icons'
  import LoadMore from '../../LoadMore.svelte'
  import type { PagedList } from '../../../paged-list.svelte.ts'

  // A diagnostic's rows inside its card: loading, why the first page failed
  // with a retry, nothing to show, or its rows with "Load more" under them.
  // `what` names the rows ("stored files"); `retry` loads the first page
  // again.
  interface Props {
    list: PagedList<Q, T, C>
    what: string
    empty: { icon: IconName; title: string; description: string }
    retry: () => void
    row: Snippet<[T]>
  }

  let { list, what, empty, retry, row }: Props = $props()
</script>

{#if list.failure}
  <div role="alert">
    <EmptyState
      icon={list.failure === 'unreachable' ? 'cloud' : 'alert'}
      title={list.failure === 'unreachable' ? 'Can’t reach Syncden' : `The ${what} couldn’t be loaded`}
      description={list.failure === 'unreachable' ? 'Check your connection, then try again.' : 'Try again in a moment.'}
    >
      <button type="button" class="btn btn-secondary mt-4" onclick={retry}>Try again</button>
    </EmptyState>
  </div>
{:else if list.items === null}
  <p class="px-4 py-3 text-[13px] text-[var(--text-muted)]" role="status">Loading…</p>
{:else if list.items.length === 0}
  <EmptyState icon={empty.icon} title={empty.title} description={empty.description} />
{:else}
  <ol class="divide-y divide-[var(--surface-border)]">
    {#each list.items as item, i (i)}
      {@render row(item)}
    {/each}
  </ol>
  {#if list.hasMore}
    <div class="px-4 py-3 border-t border-[var(--surface-border)]">
      <LoadMore {list} {what} />
    </div>
  {/if}
{/if}
