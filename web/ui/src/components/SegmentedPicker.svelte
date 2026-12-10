<script lang="ts" generics="T extends string">
  // The options on a sunken track, the picked one raised: the folder page's
  // tabs, a folder's Exclude | Include choice, the dashboard's currency. As
  // the ARIA tabs and radio group patterns have it, Tab reaches only the
  // picked option and the arrow keys move the pick.
  interface Props {
    options: { value: T; label: string }[]
    selection: T
    // What assistive tech hears it as: tabs over a page's panes, or one
    // choice among the options (a radio group).
    role?: 'tablist' | 'radiogroup'
    // What the group is called: the id of the text that names it.
    labelledBy?: string
    disabled?: boolean
  }

  let { options, selection = $bindable(), role = 'tablist', labelledBy, disabled = false }: Props = $props()

  let buttons: HTMLButtonElement[] = $state([])

  // Picks the option `step` places from the picked one, wrapping around, and
  // moves focus with it.
  function move(step: number) {
    const at = options.findIndex((o) => o.value === selection)
    const next = (at + step + options.length) % options.length
    selection = options[next].value
    buttons[next]?.focus()
  }

  function onkeydown(event: KeyboardEvent) {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key]
    if (step === undefined) return
    event.preventDefault()
    move(step)
  }
</script>

<div {role} aria-labelledby={labelledBy} class="flex gap-1 p-[3px] rounded-[calc(var(--radius-sm)+2px)] bg-[var(--bg-primary)]">
  {#each options as option, i (option.value)}
    {@const selected = option.value === selection}
    <button
      bind:this={buttons[i]}
      type="button"
      role={role === 'tablist' ? 'tab' : 'radio'}
      aria-selected={role === 'tablist' ? selected : undefined}
      aria-checked={role === 'radiogroup' ? selected : undefined}
      tabindex={selected ? 0 : -1}
      {disabled}
      onclick={() => (selection = option.value)}
      {onkeydown}
      class="flex-1 py-1.5 rounded-[var(--radius-sm)] text-[13px] transition-colors disabled:opacity-50 {selected
        ? 'bg-[var(--bg-elevated)] font-medium text-[var(--text-primary)]'
        : 'text-[var(--text-secondary)] enabled:hover:text-[var(--text-primary)]'}"
    >
      {option.label}
    </button>
  {/each}
</div>
