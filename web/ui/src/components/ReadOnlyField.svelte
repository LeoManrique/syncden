<script lang="ts">
  import MiddleText from './MiddleText.svelte'

  // A value that can't be changed, in a field's place: selectable, one line
  // cut in the middle, its whole value as a tooltip. `mono` for an
  // identifier.
  interface Props {
    value: string
    mono?: boolean
  }

  let { value, mono = false }: Props = $props()
</script>

<div class="px-2 py-[5px] rounded-[var(--radius-sm)] border border-[var(--surface-border)] bg-[var(--surface-hover)] min-w-0">
  <MiddleText text={value} tail={24} class="text-[13px] text-[var(--text-muted)] select-text {mono ? 'font-mono' : ''}" />
</div>
