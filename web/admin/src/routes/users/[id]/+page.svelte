<script lang="ts">
  import { resolve } from '$app/paths'
  import { page } from '$app/state'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import UserView from '#lib/components/users/UserView.svelte'

  // One account, by its id. Back and forward between two accounts reuse
  // this page, so the view is keyed by the id and starts over for each.
  let id = $derived(page.params.id ?? '')
</script>

<PageColumn>
  <a href={resolve('/users')} class="inline-flex items-center gap-1 text-[13px] text-[var(--accent-primary)] hover:underline">
    <Icon name="chevron-left" class="w-3.5 h-3.5" />
    Users
  </a>
  {#key id}
    <UserView userId={id} />
  {/key}
</PageColumn>
