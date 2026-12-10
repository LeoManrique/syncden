<script lang="ts">
  // One of the inspector's groups of rows, under its small capitalised title.
  interface Props {
    title: string
    children: import('svelte').Snippet
  }

  let { title, children }: Props = $props()
</script>

<div class="flex flex-col gap-1.5">
  <p class="text-[11px] font-medium uppercase tracking-[0.5px] text-[var(--text-faint)]">{title}</p>
  {@render children()}
</div>
