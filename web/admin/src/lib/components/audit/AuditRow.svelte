<script lang="ts">
  import { resolve } from '$app/paths'
  import CopyValue from '../CopyValue.svelte'
  import type { AuditEntry } from '../../api.ts'
  import { actionOf, actorOf, isKnownAction, reasonOf } from '../../audit.ts'
  import { formatWhen } from '../../dates.ts'

  // One entry of the audit log: what happened, who did it and when, with
  // where it came from; the ids and any before and after under Details. On
  // an account's own timeline the account goes unsaid.
  interface Props {
    entry: AuditEntry
    /** Whether to name the account the entry is about. */
    showUser?: boolean
  }

  let { entry, showUser = true }: Props = $props()

  let reason = $derived(reasonOf(entry))
  let hasChange = $derived(entry.before !== undefined || entry.after !== undefined)
</script>

<li class="px-4 py-3 flex flex-col gap-1.5">
  <div class="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
    <span class="text-[13px] font-medium text-[var(--text-primary)]">{actionOf(entry)}</span>
    <time datetime={entry.at} class="text-[12px] text-[var(--text-muted)] tabular-nums">{formatWhen(entry.at, navigator.language)}</time>
  </div>
  <p class="text-[12px] text-[var(--text-secondary)] [overflow-wrap:anywhere]">
    {actorOf(entry)}
    {#if entry.target_type === 'user' && entry.target_id && showUser}
      <span class="text-[var(--text-muted)]">· on</span>
      <a href={resolve('/users/[id]', { id: entry.target_id })} class="text-[var(--accent-primary)] hover:underline">an account</a>
    {:else if entry.target_type === 'stripe_event' && entry.target_id}
      <span class="text-[var(--text-muted)]">· event</span>
      <span class="font-mono">{entry.target_id}</span>
    {:else if entry.target_type === 'device' && entry.target_id}
      <span class="text-[var(--text-muted)]">· device</span>
      <span class="font-mono">{entry.target_id}</span>
      {#if entry.target_user_id && showUser}
        <span class="text-[var(--text-muted)]">of</span>
        <a href={resolve('/users/[id]', { id: entry.target_user_id })} class="text-[var(--accent-primary)] hover:underline">an account</a>
      {/if}
    {:else if entry.target_type === 'plan' && entry.target_id}
      <span class="text-[var(--text-muted)]">· on plan</span>
      <a href={resolve('/plans/[id]', { id: entry.target_id })} class="text-[var(--accent-primary)] hover:underline">{entry.target_id}</a>
    {/if}
    {#if entry.ip}
      <span class="text-[var(--text-muted)]">· from {entry.ip}</span>
    {/if}
  </p>
  {#if reason}
    <p class="text-[12px] text-[var(--text-muted)]">{reason}</p>
  {/if}
  <details class="group">
    <summary class="w-fit cursor-pointer text-[12px] text-[var(--accent-primary)] select-none">Details</summary>
    <dl class="mt-2 flex flex-col gap-1">
      {#if !isKnownAction(entry)}
        <CopyValue label="Action" value={entry.action} />
      {/if}
      <CopyValue label="Account id" value={entry.actor_id} />
      {#if entry.target_id}
        <CopyValue label="Target" value={`${entry.target_type ?? ''} ${entry.target_id}`.trim()} />
      {/if}
      {#if entry.target_user_id}
        <CopyValue label="User id" value={entry.target_user_id} />
      {/if}
      <CopyValue label="Request id" value={entry.request_id} />
    </dl>
    {#if hasChange}
      <div class="mt-2 grid gap-2 md:grid-cols-2">
        {#each [['Before', entry.before], ['After', entry.after]] as const as [label, state] (label)}
          <div class="min-w-0">
            <p class="text-[11px] text-[var(--text-muted)]">{label}</p>
            <pre class="mt-1 p-2 rounded-[6px] bg-[var(--bg-primary)] border border-[var(--surface-border)] text-[11px] font-mono overflow-x-auto">{state === undefined ? 'Nothing' : JSON.stringify(state, null, 2)}</pre>
          </div>
        {/each}
      </div>
    {/if}
  </details>
</li>
