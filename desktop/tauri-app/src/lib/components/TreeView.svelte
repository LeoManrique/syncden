<script lang="ts" generics="T">
  import TreeNode from './TreeNode.svelte'
  import type { TreeState } from './treeState.svelte'
  import { nodeKey, type TreeNode as TreeNodeType } from '../utils/fileTree'
  import type { Snippet } from 'svelte'

  // A stateless tree: `state` is the screen's `TreeState`, and `roots` come in
  // display order. `fileRow` renders each leaf. `groupTrailing`, when given,
  // fills the end of each root's row and shows the root's name in medium weight.
  interface Props {
    roots: TreeNodeType<T>[]
    state: TreeState
    fileRow: Snippet<[T, number]>
    groupTrailing?: Snippet<[TreeNodeType<T>]>
  }

  let { roots, state, fileRow, groupTrailing }: Props = $props()
</script>

{#each roots as root (nodeKey(root))}
  <TreeNode
    node={root}
    level={0}
    expanded={state.expanded}
    onToggle={(key) => state.toggle(key)}
    {fileRow}
    {groupTrailing}
  />
{/each}
