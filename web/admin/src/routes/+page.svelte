<script lang="ts">
  import { onMount } from 'svelte'
  import { resolve } from '$app/paths'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import ProgressBar from '@syncden/ui/components/ProgressBar.svelte'
  import StatusGlyph from '@syncden/ui/components/StatusGlyph.svelte'
  import ToneMark from '@syncden/ui/components/ToneMark.svelte'
  import { formatSize, pluralize } from '@syncden/ui/utils/format'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import { api } from '#lib/api.ts'
  import { attentionItems, diskUsedPercent, statusCounts, type OverviewLink } from '#lib/overview.ts'
  import { sessionEnded } from '#lib/session.svelte.ts'
  import { usersSearch, type UserFilterValues } from '#lib/users.ts'

  // The console's first page: what needs the operator, the counts of
  // accounts, the storage in use against the disk, and links to Stripe and
  // Grafana. An attention line or count links to the list that holds it,
  // when there is one.

  const overview = new Loader(api.overview, sessionEnded)

  onMount(() => {
    void overview.load()
  })

  function href(link: OverviewLink): string {
    return `${resolve(link.path)}${link.search}`
  }

  function usersHref(filters: Partial<UserFilterValues>): string {
    return `${resolve('/users')}${usersSearch(filters)}`
  }
</script>

{#snippet count(label: string, value: number, link: string | null)}
  {#if link}
    <a href={link} class="card p-4 flex flex-col gap-0.5 hover:bg-[var(--surface-hover)] transition-colors">
      <span class="text-[22px] font-semibold tabular-nums text-[var(--text-primary)]">{value}</span>
      <span class="text-[12px] text-[var(--text-muted)]">{label}</span>
    </a>
  {:else}
    <div class="card p-4 flex flex-col gap-0.5">
      <span class="text-[22px] font-semibold tabular-nums text-[var(--text-primary)]">{value}</span>
      <span class="text-[12px] text-[var(--text-muted)]">{label}</span>
    </div>
  {/if}
{/snippet}

{#snippet countRow(label: string, value: number, link: string, note?: string)}
  <li>
    <a href={link} class="px-4 py-2.5 flex items-center gap-3 hover:bg-[var(--surface-hover)] transition-colors">
      <span class="min-w-0 flex-1 truncate text-[13px] text-[var(--text-primary)]">{label}</span>
      {#if note}
        <span class="badge badge-neutral">{note}</span>
      {/if}
      <span class="shrink-0 text-[13px] tabular-nums text-[var(--text-secondary)]">{value}</span>
    </a>
  </li>
{/snippet}

<PageColumn>
  <PageHeader title="Overview" />

  {#if overview.failure}
    <LoadFailed failure={overview.failure} what="The overview" onRetry={() => void overview.load()} />
  {:else if overview.data}
    {@const o = overview.data}
    {@const attention = attentionItems(o)}
    {@const statuses = statusCounts(o.counts.statuses)}
    {@const diskUsed = diskUsedPercent(o.storage)}

    <section class="card overflow-hidden" aria-labelledby="attention-title">
      {#if attention.length === 0}
        <div class="p-5 phone:p-4 flex items-center gap-4">
          <StatusGlyph icon="check" tone="fine" size={40} />
          <div class="min-w-0">
            <h2 id="attention-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Nothing needs attention</h2>
            <p class="text-[12px] text-[var(--text-muted)]">Webhooks, payments, the reconcile, overrides and the disk are all in order.</p>
          </div>
        </div>
      {:else}
        <div class="px-4 pt-3.5 pb-2.5 border-b border-[var(--surface-border)]">
          <h2 id="attention-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Needs attention</h2>
        </div>
        <ul class="divide-y divide-[var(--surface-border)]">
          {#each attention as item (item.key)}
            <li>
              {#if item.link}
                <a href={href(item.link)} class="px-4 py-3 flex items-center gap-3 hover:bg-[var(--surface-hover)] transition-colors">
                  <ToneMark tone={item.tone} />
                  <span class="min-w-0 flex-1 text-[13px] text-[var(--text-primary)]">{item.text}</span>
                  <Icon name="chevron-right" class="w-3.5 h-3.5 shrink-0 text-[var(--text-muted)]" />
                </a>
              {:else}
                <div class="px-4 py-3 flex items-center gap-3">
                  <ToneMark tone={item.tone} />
                  <span class="min-w-0 flex-1 text-[13px] text-[var(--text-primary)]">{item.text}</span>
                </div>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <section class="grid gap-3 grid-cols-2 md:grid-cols-5" aria-label="Accounts">
      {@render count('Users', o.counts.users, usersHref({}))}
      {@render count('New in 7 days', o.counts.new_7d, usersHref({ joined: 7 }))}
      {@render count('New in 30 days', o.counts.new_30d, usersHref({ joined: 30 }))}
      {@render count('Active in 24 hours', o.counts.active_24h, usersHref({ active: 1 }))}
      {@render count('Devices seen in 24 hours', o.counts.devices_24h, null)}
    </section>

    <div class="grid gap-4 md:grid-cols-2 items-start">
      <section class="card overflow-hidden" aria-labelledby="plans-title">
        <div class="px-4 pt-3.5 pb-2.5 border-b border-[var(--surface-border)]">
          <h2 id="plans-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Users per plan</h2>
        </div>
        <ul class="divide-y divide-[var(--surface-border)]">
          {#each o.counts.plans as row (row.plan.id)}
            {@render countRow(row.plan.name, row.users, usersHref({ plan: row.plan.id }), row.retired ? 'Retired' : undefined)}
          {/each}
        </ul>
      </section>

      <section class="card overflow-hidden" aria-labelledby="statuses-title">
        <div class="px-4 pt-3.5 pb-2.5 border-b border-[var(--surface-border)]">
          <h2 id="statuses-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Subscriptions</h2>
        </div>
        <ul class="divide-y divide-[var(--surface-border)]">
          {#each statuses as row (row.status)}
            {@render countRow(row.label, row.count, usersHref({ status: row.status }))}
          {/each}
        </ul>
      </section>
    </div>

    <section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="storage-title">
      <h2 id="storage-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Storage</h2>
      <p class="text-[13px] text-[var(--text-secondary)] tabular-nums">
        <span class="text-[var(--text-primary)] font-semibold">{formatSize(o.storage.used_bytes)}</span> stored for
        {pluralize(o.counts.users, 'account')}
      </p>
      {#if diskUsed !== null && o.storage.disk_total_bytes !== undefined && o.storage.disk_free_bytes !== undefined}
        <ProgressBar percent={diskUsed} warning={o.attention.disk_low} />
        <p class="text-[12px] text-[var(--text-muted)] tabular-nums">
          {formatSize(o.storage.disk_free_bytes)} free of the disk’s {formatSize(o.storage.disk_total_bytes)}
        </p>
      {:else}
        <p class="text-[12px] text-[var(--text-muted)]">The relay couldn’t read the disk’s size.</p>
      {/if}
    </section>

    <section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="links-title">
      <h2 id="links-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Elsewhere</h2>
      {#if o.links.stripe_billing || o.links.grafana}
        <div class="flex flex-wrap gap-2">
          {#if o.links.stripe_billing}
            <a href={o.links.stripe_billing} target="_blank" rel="noreferrer" class="btn btn-secondary">
              Revenue in Stripe
              <Icon name="external" class="w-3.5 h-3.5" />
            </a>
          {/if}
          {#if o.links.grafana}
            <a href={o.links.grafana} target="_blank" rel="noreferrer" class="btn btn-secondary">
              Relay metrics in Grafana
              <Icon name="external" class="w-3.5 h-3.5" />
            </a>
          {/if}
        </div>
      {/if}
      {#if !o.links.stripe_billing}
        <p class="text-[12px] text-[var(--text-muted)]">Billing is off, so there is no revenue to see.</p>
      {/if}
      {#if !o.links.grafana}
        <p class="text-[12px] text-[var(--text-muted)]">No Grafana is linked: the relay’s GRAFANA_URL is unset.</p>
      {/if}
    </section>
  {:else}
    <LoadingCard />
  {/if}
</PageColumn>
