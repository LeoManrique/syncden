<script lang="ts">
  // The folder a diagnostic reads, out of the account's folders, with "All
  // folders" first when the diagnostic offers it.
  interface Props {
    label: string
    folders: string[]
    allFolders?: boolean
    value: string
    onChange: (folderId: string) => void
  }

  let { label, folders, allFolders = false, value, onChange }: Props = $props()
</script>

<select class="input max-w-full" aria-label={label} {value} onchange={(e) => onChange(e.currentTarget.value)}>
  {#if allFolders}
    <option value="">All folders</option>
  {/if}
  {#each folders as folder (folder)}
    <option value={folder}>{folder}</option>
  {/each}
</select>
