<script lang="ts" generics="T">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import Self from './TreeNode.svelte'
  import { nodeKey, type TreeNode } from '../utils/fileTree'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import type { Snippet } from 'svelte'

  interface Props {
    node: TreeNode<T>
    level: number
    expanded: Set<string>
    onToggle: (key: string) => void
    fileRow: Snippet<[T, number]>
    groupTrailing?: Snippet<[TreeNode<T>]>
  }

  let { node, level, expanded, onToggle, fileRow, groupTrailing }: Props = $props()

  let key = $derived(nodeKey(node))
  let isOpen = $derived(expanded.has(key))
  let indent = $derived(level * ContractLayout.treeIndentStep + ContractLayout.treeIndentBase)
  // The row's trailing content when it heads a group.
  let trailing = $derived(level === 0 ? groupTrailing : undefined)
</script>

{#if node.isFolder}
  <!-- The disclosure is its own button, and a group's trailing content sits
       beside it, so its link is never a button inside a button. -->
  <div class="tree-item flex items-center pr-3">
    <div
      class="flex-1 min-w-0 flex items-center py-1 cursor-pointer select-none"
      style:padding-left="{indent}px"
      onclick={() => onToggle(key)}
      onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); onToggle(key) } }}
      role="button"
      tabindex="0"
    >
      <span class="w-4 h-4 shrink-0 flex items-center justify-center mr-1">
        {#if node.children.length > 0}
          <Icon
            name="chevron-right"
            class="w-3 h-3 text-[var(--text-faint)] transition-transform duration-200 {isOpen ? 'rotate-90' : ''}"
          />
        {/if}
      </span>
      <span class="mr-2 shrink-0">
        <Icon name={isOpen ? 'folder-open' : 'folder-closed'} class="w-4 h-4 text-[var(--status-warning)]" />
      </span>
      <span class="truncate text-[13px] text-[var(--text-primary)]" class:font-medium={trailing !== undefined}>{node.name}</span>
    </div>
    {#if trailing}
      <div class="shrink-0 pl-2">{@render trailing(node)}</div>
    {/if}
  </div>
  {#if isOpen}
    {#each node.children as child (nodeKey(child))}
      <Self node={child} level={level + 1} {expanded} {onToggle} {fileRow} {groupTrailing} />
    {/each}
  {/if}
{:else if node.file}
  {@render fileRow(node.file, indent)}
{/if}
