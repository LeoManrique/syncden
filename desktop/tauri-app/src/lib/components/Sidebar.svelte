<script lang="ts">
  import BrandMark from '@syncden/ui/components/BrandMark.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import ProgressBar from '@syncden/ui/components/ProgressBar.svelte'
  import ToneMark from '@syncden/ui/components/ToneMark.svelte'
  import { billingStore } from '../stores/billing.svelte'
  import { issueStore } from '../stores/issues.svelte'
  import { toneColor, type StatusTone } from '@syncden/ui/components/tone'
  import { relayStore } from '../stores/relay.svelte'
  import { navStore, pageIcon, pageTitle, type Page } from '../stores/nav.svelte'
  import { platformStore } from '../stores/platform.svelte'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { fillCopy, formatSize, planTitle } from '@syncden/ui/utils/format'

  // The left navigation rail: the brand with the status
  // line, the places (Home, Files and Activity), and at the foot the storage
  // meter and the account row with the Settings gear.

  let line = $derived(issueStore.statusLine)

  // An issue or work in progress reads in its colour; a calm line is muted
  // beside its dot.
  function lineTextColor(tone: StatusTone): string {
    return tone === 'fine' || tone === 'quiet' ? 'var(--text-muted)' : toneColor[tone]
  }

  // The signed-in email, or the page's name when the relay sent none.
  let accountLabel = $derived(relayStore.status?.user_email || pageTitle('account'))
  let accountActive = $derived(navStore.section === 'account')
  let settingsActive = $derived(navStore.section === 'settings')
  let settingsTitle = $derived(
    platformStore.settingsShortcut
      ? `${pageTitle('settings')}  ${platformStore.settingsShortcut}`
      : pageTitle('settings'),
  )
</script>

{#snippet item(page: Page)}
  {@const active = navStore.section === page}
  <li>
    <button
      type="button"
      onclick={() => navStore.go(page)}
      aria-current={active ? 'page' : undefined}
      class="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-[8px] text-sm transition-colors duration-150
        {active
          ? 'bg-[var(--accent-subtle)] text-[var(--accent-primary)]'
          : 'text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'}"
    >
      <span class="w-[18px] flex justify-center shrink-0"><Icon name={pageIcon(page)} class="w-[15px] h-[15px]" /></span>
      <span class="flex-1 text-left truncate {active ? 'font-medium' : ''}">{pageTitle(page)}</span>
    </button>
  </li>
{/snippet}

<!-- The width is the layout contract's, through a `style:` directive, since
     Tailwind cannot read a constant. -->
<aside class="shrink-0 h-full flex flex-col bg-[var(--bg-secondary)] border-r border-[var(--surface-border)]" style:width="{ContractLayout.sidebarWidth}px">
  <!-- Brand: the mark, the name and the status line: the top issue in a few
       words, or what the app is doing. A click goes Home. -->
  <button type="button" onclick={() => navStore.go('home')} title={ContractCopy.shellBrandHelp} class="shrink-0 w-full p-3 flex items-center gap-2.5 text-left">
    <BrandMark />
    <span class="min-w-0 flex-1 flex flex-col gap-0.5">
      <span class="text-sm font-semibold tracking-tight text-[var(--text-primary)]">Syncden</span>
      <span class="flex items-start gap-[5px] min-w-0">
        <ToneMark tone={line.tone} class={line.tone === 'busy' ? 'mt-0.5' : 'mt-1'} />
        <span class="text-[11px] line-clamp-2 [overflow-wrap:anywhere]" style:color={lineTextColor(line.tone)}>{line.text}</span>
      </span>
    </span>
  </button>

  <nav class="flex-1 overflow-y-auto p-2 border-t border-[var(--surface-border)]">
    <ul class="flex flex-col gap-0.5">
      {@render item('home')}
      {@render item('files')}
      {@render item('activity')}
    </ul>
  </nav>

  <!-- How full the plan is, the most asked billing question. Left out until
       billing has loaded; a click opens Account, where the plan and Manage
       plan are. -->
  {#if billingStore.me}
    {@const me = billingStore.me}
    <button
      type="button"
      onclick={() => navStore.go('account')}
      title={ContractCopy.shellStorageHelp}
      class="shrink-0 w-full p-3 flex flex-col gap-1.5 text-left"
    >
      <span class="w-full flex items-center justify-between gap-2 text-[11px]">
        <span class="font-medium text-[var(--text-secondary)]">{ContractCopy.shellStorageLabel}</span>
        <span class="text-[var(--text-muted)] truncate">
          {fillCopy(ContractCopy.shellStoragePlan, { plan: planTitle(me.plan_name, me.plan_id) })}
        </span>
      </span>
      <span class="w-full"><ProgressBar percent={billingStore.storagePercent} warning={billingStore.storageWarning} /></span>
      <span
        class="text-[11px] tabular-nums {billingStore.storageWarning ? 'text-[var(--status-warning)]' : 'text-[var(--text-muted)]'}"
      >
        {fillCopy(ContractCopy.shellStorageUsed, {
          used: formatSize(me.storage_bytes_used),
          quota: formatSize(me.storage_bytes_quota),
        })}
      </span>
    </button>
  {/if}

  <!-- Who is signed in (a click opens Account) and the Settings gear, which
       the shortcut toggles too. -->
  <div class="shrink-0 border-t border-[var(--surface-border)] px-1.5 py-2 flex items-center gap-1">
    <button
      type="button"
      onclick={() => navStore.go('account')}
      aria-current={accountActive ? 'page' : undefined}
      title={ContractCopy.shellAccountHelp}
      class="min-w-0 flex-1 flex items-center gap-2 px-1.5 py-[5px] rounded-[8px] text-xs transition-colors
        {accountActive
          ? 'bg-[var(--accent-subtle)] text-[var(--accent-primary)] font-medium'
          : 'text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]'}"
    >
      <Icon name={pageIcon('account')} class="w-[22px] h-[22px] shrink-0 {accountActive ? '' : 'text-[var(--text-muted)]'}" />
      <span class="min-w-0 truncate">{accountLabel}</span>
    </button>
    <button
      type="button"
      onclick={() => navStore.toggleSettings()}
      aria-current={settingsActive ? 'page' : undefined}
      aria-label={pageTitle('settings')}
      title={settingsTitle}
      class="shrink-0 w-[30px] h-[30px] flex items-center justify-center rounded-[8px] transition-colors
        {settingsActive
          ? 'bg-[var(--accent-subtle)] text-[var(--accent-primary)]'
          : 'text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'}"
    >
      <Icon name={pageIcon('settings')} class="w-[15px] h-[15px]" />
    </button>
  </div>
</aside>
