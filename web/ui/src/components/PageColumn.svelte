<script lang="ts">
  import { ContractLayout } from '../contract/layout'

  // A page's column: padded, its sections 16 px apart, no wider than the
  // contract's `pageWidth`, centred in a wider window. It scrolls as a whole,
  // unless `scrolls={false}`, where it fills the window's height as a flex column.
  interface Props {
    scrolls?: boolean
    children: import('svelte').Snippet
  }

  let { scrolls = true, children }: Props = $props()
</script>

<main class="flex-1 min-h-0 {scrolls ? 'overflow-y-auto' : 'flex flex-col overflow-hidden'}">
  <div
    class="mx-auto p-6 phone:px-4 phone:pt-4 space-y-4 {scrolls ? 'pb-12' : 'flex-1 min-h-0 w-full flex flex-col'}"
    style:max-width="{ContractLayout.pageWidth}px"
  >
    {@render children()}
  </div>
</main>
