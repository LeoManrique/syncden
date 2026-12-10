<script lang="ts" generics="Q, T, C">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import type { PagedList } from '../paged-list.svelte.ts'

  // A paged log's "Load more" under its items, while a page past them
  // exists, with the failure of the last try. `what` names the items in
  // that line: "entries", "events".
  let { list, what }: { list: PagedList<Q, T, C>; what: string } = $props()
</script>

{#if list.hasMore}
  <div class="flex flex-col items-center gap-2">
    <button type="button" class="btn btn-secondary" disabled={list.loadingMore} onclick={() => void list.more()}>
      {#if list.loadingMore}
        <Icon name="sync" class="w-3.5 h-3.5 animate-spin" />
        Loading…
      {:else}
        Load more
      {/if}
    </button>
    {#if list.moreFailed}
      <p class="text-[12px] text-[var(--status-error)]" role="alert">Couldn’t load more {what}. Try again.</p>
    {/if}
  </div>
{/if}
