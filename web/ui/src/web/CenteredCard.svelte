<script lang="ts">
  import type { Snippet } from 'svelte'
  import { ContractLayout } from '../contract/layout'

  // A card alone in the window, its content centred: the sign-in page and
  // the frame's waits and failures.
  let { children }: { children: Snippet } = $props()
</script>

<div class="min-h-dvh flex flex-col items-center px-4 pt-[min(88px,12vh)] pb-4 bg-[var(--bg-primary)]">
  <div class="card w-full p-7 phone:p-5 flex flex-col items-center gap-3.5 text-center" style:max-width="{ContractLayout.centeredCardWidth}px">
    {@render children()}
  </div>
</div>
