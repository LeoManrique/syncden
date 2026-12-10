<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import {
    folderMarkColor,
    folderMarkIcon,
    folderMarkWords,
    folderMarkWordsColor,
    type FolderMark,
  } from '../stores/folderState'

  // A folder state's small mark and its words, on a folder row and the folder page.
  let { mark }: { mark: FolderMark } = $props()
</script>

<span class="inline-flex items-center gap-1.5 shrink-0 whitespace-nowrap">
  <span class="w-4 h-4 flex items-center justify-center" style:color={folderMarkColor(mark)}>
    <Icon
      name={mark.kind === 'syncing' ? 'sync' : folderMarkIcon(mark)}
      class="w-2.5 h-2.5 {mark.kind === 'syncing' ? 'animate-spin' : ''}"
    />
  </span>
  <span class="text-xs" style:color={folderMarkWordsColor(mark)}>{folderMarkWords(mark)}</span>
</span>
