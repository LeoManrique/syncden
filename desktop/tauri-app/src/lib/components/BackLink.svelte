<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { configStore } from '../stores/config.svelte'
  import { folderOf, navStore, pageTitle } from '../stores/nav.svelte'

  // "‹ Home" over a pushed page: back to the page it was opened from. A
  // folder's page goes by its folder's name, which only the config knows.
  let title = $derived.by(() => {
    const id = folderOf(navStore.parent)
    return id === null ? pageTitle(navStore.parent) : configStore.nameOf(id)
  })
</script>

<button
  type="button"
  onclick={() => navStore.pop()}
  class="self-start flex items-center gap-1 text-xs font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
>
  <Icon name="chevron-left" class="w-2.5 h-2.5" />
  {title}
</button>
