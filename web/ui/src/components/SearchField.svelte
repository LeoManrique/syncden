<script lang="ts">
  import Icon from './Icon.svelte'
  import { ContractCopy } from '../contract/copy'

  // A text field with a magnifier in the standard field chrome, and a clear
  // button while it holds text.
  interface Props {
    placeholder: string
    value: string
    class?: string
  }

  let { placeholder, value = $bindable(), class: klass = '' }: Props = $props()
</script>

<label
  class="input flex items-center gap-1.5 focus-within:border-[var(--accent-primary)] focus-within:shadow-[0_0_0_2px_var(--accent-glow)] {klass}"
>
  <Icon name="search" class="w-3 h-3 shrink-0 text-[var(--text-muted)]" />
  <input type="text" bind:value {placeholder} class="flex-1 min-w-0 bg-transparent outline-none placeholder:text-[var(--text-faint)]" />
  {#if value}
    <button
      type="button"
      onclick={() => (value = '')}
      class="shrink-0 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
      title={ContractCopy.filesClearSearch}
      aria-label={ContractCopy.filesClearSearch}
    >
      <Icon name="x" class="w-2.5 h-2.5" />
    </button>
  {/if}
</label>
