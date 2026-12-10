<script lang="ts">
  // A filled status capsule: a label in its status colour on the matching
  // tinted background, with an optional pulsing dot for an in-flight state.
  interface Props {
    label: string
    color: string
    bgColor: string
    dot?: boolean
  }

  let { label, color, bgColor, dot = false }: Props = $props()
</script>

<span
  class="text-[11px] font-medium shrink-0 px-2 py-0.5 rounded-full whitespace-nowrap"
  style:color
  style:background-color={bgColor}
>
  {#if dot}
    <span class="inline-block w-1.5 h-1.5 rounded-full animate-pulse mr-1 align-middle" style:background-color={color}></span>
  {/if}
  {label}
</span>
