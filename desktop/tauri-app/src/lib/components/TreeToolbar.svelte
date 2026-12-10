<script lang="ts">
  import { ContractCopy } from '@syncden/ui/contract/copy'

  // The Expand All and Collapse All bar over a file tree, with the file count.
  // Both buttons disable while there is no directory to open.
  interface Props {
    onExpandAll: () => void
    onCollapseAll: () => void
    countLabel: string
    disabled?: boolean
  }

  let { onExpandAll, onCollapseAll, countLabel, disabled = false }: Props = $props()

  const buttonClass =
    'text-xs font-medium text-[var(--text-secondary)] enabled:hover:text-[var(--text-primary)] transition-colors disabled:opacity-50'
</script>

<div class="flex items-center gap-3 px-3 py-2 border-b border-[var(--surface-border)]">
  <button type="button" onclick={onExpandAll} {disabled} class={buttonClass}>{ContractCopy.filesExpandAll}</button>
  <button type="button" onclick={onCollapseAll} {disabled} class={buttonClass}>{ContractCopy.filesCollapseAll}</button>
  <span class="flex-1"></span>
  <span class="text-[11px] text-[var(--text-muted)]">{countLabel}</span>
</div>
