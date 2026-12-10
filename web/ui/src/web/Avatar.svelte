<script lang="ts">
  import type { Person } from './person'

  // The person's Google picture, or the first letter of their name on an
  // accent disc when there is none or it fails to load. Google serves the
  // picture only without a referrer.
  interface Props {
    user: Person
    size?: number
  }

  let { user, size = 24 }: Props = $props()

  let failed = $state(false)
  let initial = $derived((user.name || user.email || '?').charAt(0).toUpperCase())
</script>

{#if user.picture && !failed}
  <img
    src={user.picture}
    alt=""
    referrerpolicy="no-referrer"
    width={size}
    height={size}
    class="shrink-0 rounded-full object-cover"
    onerror={() => (failed = true)}
  />
{:else}
  <span
    aria-hidden="true"
    class="shrink-0 rounded-full flex items-center justify-center bg-[var(--accent-subtle)] text-[var(--accent-primary)] font-semibold"
    style:width="{size}px"
    style:height="{size}px"
    style:font-size="{Math.round(size * 0.45)}px"
  >
    {initial}
  </span>
{/if}
