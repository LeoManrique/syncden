<script lang="ts">
  // A switch, fully controlled: the parent owns `active` and flips it in
  // `onToggle`. `disabled` renders it inert and dimmed, `describedBy` names
  // the element that says why, and `id` lets a form's label name it.
  interface Props {
    id?: string
    active: boolean
    onToggle: () => void
    title?: string
    disabled?: boolean
    describedBy?: string
  }
  let { id, active, onToggle, title, disabled = false, describedBy }: Props = $props()
</script>

<button
  {id}
  type="button"
  class="toggle {active ? 'active' : ''}"
  onclick={onToggle}
  aria-pressed={active}
  aria-describedby={describedBy}
  {title}
  {disabled}
>
  <span class="toggle-knob"></span>
</button>
