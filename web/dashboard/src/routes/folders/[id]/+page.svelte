<script lang="ts">
  import { resolve } from '$app/paths'
  import { page } from '$app/state'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import FolderView from '#lib/components/folders/FolderView.svelte'

  // One folder, by its id: the relay stores no folder names. Back and
  // forward between two folders reuse this page, so the view is keyed by the
  // id and starts over for each.
  let id = $derived(page.params.id ?? '')
</script>

<PageColumn>
  <a href={resolve('/folders')} class="inline-flex items-center gap-1 text-[13px] text-[var(--accent-primary)] hover:underline">
    <Icon name="chevron-left" class="w-3.5 h-3.5" />
    Folders
  </a>
  {#key id}
    <FolderView folderId={id} />
  {/key}
</PageColumn>
