<script lang="ts">
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import type { EventFeed } from '../stores/activity.svelte'

  // A feed with nothing to list yet: placeholder rows while its first read
  // is out, or the failure with a Retry.
  let { feed }: { feed: EventFeed } = $props()
</script>

<div class="card">
  {#if feed.failed}
    <EmptyState icon="failed" title={ContractCopy.activityLoadFailed}>
      <button type="button" class="btn btn-secondary" disabled={feed.loading} onclick={() => void feed.retry()}>
        {ContractCopy.filesRetry}
      </button>
    </EmptyState>
  {:else}
    <div class="p-4 flex flex-col gap-3.5">
      {#each { length: 4 } as _, i (i)}
        <Skeleton class="h-[26px] w-full" />
      {/each}
    </div>
  {/if}
</div>
