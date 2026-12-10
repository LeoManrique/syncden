<script lang="ts">
  import FormField from '@syncden/ui/components/FormField.svelte'
  import PatternTextArea from './PatternTextArea.svelte'
  import SegmentedPicker from '@syncden/ui/components/SegmentedPicker.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { FolderMode } from '@syncden/ui/contract/types'

  // A folder's rules as text: the Exclude | Include choice, then the ignore
  // list alone, or the include list over the ignore list. The "?" help row is
  // the caller's. Switching the choice keeps both texts.
  interface Props {
    mode: FolderMode
    // The include list's text, one pattern per line.
    include: string
    // The ignore list's text, one pattern per line.
    patterns: string
    disabled?: boolean
  }

  let { mode = $bindable(), include = $bindable(), patterns = $bindable(), disabled = false }: Props = $props()

  const modeOptions = [
    { value: FolderMode.Except, label: ContractCopy.foldersModeExcept },
    { value: FolderMode.Only, label: ContractCopy.foldersModeOnly },
  ]

  let only = $derived(mode === FolderMode.Only)
</script>

<SegmentedPicker options={modeOptions} bind:selection={mode} role="radiogroup" {disabled} />
{#if only}
  <FormField label={ContractCopy.foldersIncludeLabel}>
    <PatternTextArea
      bind:value={include}
      {disabled}
      placeholder={ContractCopy.foldersIncludePlaceholder}
      label={ContractCopy.foldersIncludeLabel}
    />
  </FormField>
{/if}
<div class="flex flex-col gap-[5px] min-w-0">
  {#if only}
    <span class="text-xs font-medium text-[var(--text-secondary)]">{ContractCopy.foldersExceptLabel}</span>
  {/if}
  <PatternTextArea bind:value={patterns} {disabled} label={only ? ContractCopy.foldersExceptLabel : undefined} />
</div>
