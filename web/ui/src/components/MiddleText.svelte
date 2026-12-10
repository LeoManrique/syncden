<script lang="ts">
  // One line of text elided in the middle when it is too long: the head
  // shrinks behind an ellipsis and the last `tail` characters always show, so
  // a path keeps its folder's name and a name its ending. The whole text is
  // the tooltip.
  interface Props {
    text: string
    tail?: number
    class?: string
  }

  let { text, tail = 12, class: className = '' }: Props = $props()

  let split = $derived(Math.max(0, text.length - tail))
</script>

<span class="flex min-w-0 whitespace-nowrap {className}" title={text}>
  <span class="truncate">{text.slice(0, split)}</span>
  <span class="shrink-0">{text.slice(split)}</span>
</span>
