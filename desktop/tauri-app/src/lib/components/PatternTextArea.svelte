<script lang="ts">
  import { ContractCopy } from '@syncden/ui/contract/copy'

  // The monospaced text area itself, one pattern per line, with its
  // placeholder while empty. An ignore list by default; a folder's "Sync
  // only" list passes its own placeholder and name.
  interface Props {
    value: string
    disabled?: boolean
    placeholder?: string
    label?: string
  }

  let {
    value = $bindable(),
    disabled = false,
    placeholder = ContractCopy.foldersPatternPlaceholder,
    label = ContractCopy.settingsIgnoreTitle,
  }: Props = $props()
</script>

<textarea
  bind:value
  {disabled}
  {placeholder}
  rows="5"
  spellcheck="false"
  autocapitalize="off"
  autocomplete="off"
  aria-label={label}
  class="input font-mono resize-y min-h-24 max-h-56"
></textarea>
