<script lang="ts">
  import { resolve } from '$app/paths'
  import StatusGlyph from '@syncden/ui/components/StatusGlyph.svelte'
  import { toneColor } from '@syncden/ui/components/tone'
  import type { Health } from '../../health.ts'

  // Home's headline: whether the account needs anything, and the action that
  // fixes it. A problem tints the card's border with its tone.
  let { health }: { health: Health } = $props()

  let border = $derived(
    health.tone === 'error' || health.tone === 'warning'
      ? `color-mix(in srgb, ${toneColor[health.tone]} 35%, transparent)`
      : undefined,
  )
</script>

<section class="card p-5 phone:p-4 flex items-center gap-4 phone:flex-col phone:items-start" style:border-color={border}>
  <StatusGlyph icon={health.icon} tone={health.tone} />
  <div class="min-w-0 flex-1 flex flex-col gap-1">
    <h2 class="text-[19px] font-semibold tracking-tight text-[var(--text-primary)]">{health.title}</h2>
    <p class="text-[13px] text-[var(--text-secondary)]">{health.body}</p>
  </div>
  {#if health.action}
    <a href={resolve(health.action.path)} class="btn btn-primary shrink-0">{health.action.label}</a>
  {/if}
</section>
