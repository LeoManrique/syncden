<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import CenteredCard from '@syncden/ui/web/CenteredCard.svelte'
  import Unreachable from '@syncden/ui/web/Unreachable.svelte'
  import { session } from '../session.svelte.ts'

  // What the window holds until the relay has said who is signed in: a
  // spinner while it is asked (and while a signed-out person is on the way
  // to sign in), or why it could not be asked, with a retry.
</script>

<svelte:head>
  <title>Syncden</title>
</svelte:head>

{#if session.phase === 'unreachable'}
  <CenteredCard>
    <Unreachable onRetry={() => void session.retry()} />
  </CenteredCard>
{:else}
  <div class="min-h-dvh flex items-center justify-center bg-[var(--bg-primary)]" role="status">
    <Icon name="sync" class="w-6 h-6 animate-spin text-[var(--text-faint)]" />
    <span class="sr-only">Loading</span>
  </div>
{/if}
