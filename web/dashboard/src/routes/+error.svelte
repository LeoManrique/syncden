<script lang="ts">
  import { resolve } from '$app/paths'
  import { page } from '$app/state'
  import EmptyState from '@syncden/ui/components/EmptyState.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'

  // A page that failed to load, inside the frame. A path the app has no
  // page for lands here as a 404; the dashboard's pages load their data
  // themselves, so nothing else is expected to.
  let notFound = $derived(page.status === 404)
</script>

<PageColumn>
  <PageHeader title={notFound ? 'Page not found' : 'Something went wrong'} />
  <div class="card">
    <EmptyState
      icon={notFound ? 'search' : 'alert'}
      title={notFound ? 'There is no page at this address.' : 'This page could not be shown.'}
      description={notFound ? 'It may have moved, or the link may be mistyped.' : 'Reload the page to try again.'}
    >
      <a href={resolve('/')} class="btn btn-secondary mt-4">Go to Home</a>
    </EmptyState>
  </div>
</PageColumn>
