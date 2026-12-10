<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { api } from '../api.ts'

  // The filter a user page's link sets on a log: the account it narrows the
  // log to, by email once known (its id stands in until then, or when the
  // account is gone), with a button that removes it.
  let { userId, onRemove }: { userId: string; onRemove: () => void } = $props()

  let known = $state<{ id: string; email: string } | null>(null)

  $effect(() => {
    const id = userId
    if (known?.id === id) return
    api.user(id).then(
      (user) => {
        if (userId === id) known = { id, email: user.email }
      },
      () => {},
    )
  })
</script>

<div class="flex items-center gap-2">
  <span class="inline-flex items-center gap-1 pl-2.5 pr-1 py-0.5 rounded-full text-xs font-medium bg-[var(--accent-subtle)] text-[var(--accent-primary)] [overflow-wrap:anywhere]">
    Account: {known?.id === userId ? known.email : userId}
    <button
      type="button"
      class="w-5 h-5 shrink-0 flex items-center justify-center rounded-full hover:bg-[var(--surface-hover)]"
      aria-label="Remove the account filter"
      onclick={onRemove}
    >
      <Icon name="x" class="w-2.5 h-2.5" />
    </button>
  </span>
</div>
