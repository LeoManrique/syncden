<script lang="ts">
  import { ContractLayout } from '@syncden/ui/contract/layout'

  // A list with the inspector of its picked item beside it, or covering it when
  // too narrow for both. The list stays mounted, so its scroll and focus
  // survive. It is `height` px tall, or fills its flex column without one.
  interface Props {
    showsInspector: boolean
    height?: number
    list: import('svelte').Snippet
    inspector: import('svelte').Snippet
  }

  let { showsInspector, height, list, inspector }: Props = $props()

  const gap = 16

  // Unmeasured until the first layout; treated as wide meanwhile, so a page
  // that opens with something picked never flashes the inspector alone.
  let width = $state(0)
  let narrow = $derived(width > 0 && width < ContractLayout.optionsColumnMinWidth + gap + ContractLayout.fileInspectorWidth)
  let covered = $derived(narrow && showsInspector)
</script>

<div
  class="relative flex items-stretch"
  class:flex-1={height === undefined}
  class:min-h-0={height === undefined}
  style:gap="{gap}px"
  style:height={height === undefined ? undefined : `${height}px`}
  bind:clientWidth={width}
>
  <!-- Covered, the list keeps the whole split's box, hidden and out of the
       tab order, so its layout and scroll are what they were. -->
  <div class={covered ? 'absolute inset-0 invisible flex' : 'contents'} aria-hidden={covered} inert={covered}>
    {@render list()}
  </div>
  {#if showsInspector}
    <div class="shrink-0 min-w-0" class:flex-1={narrow} style:width={narrow ? undefined : `${ContractLayout.fileInspectorWidth}px`}>
      {@render inspector()}
    </div>
  {/if}
</div>
