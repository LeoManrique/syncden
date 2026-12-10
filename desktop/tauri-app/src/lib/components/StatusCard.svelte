<script lang="ts">
  import StatusGlyph from '@syncden/ui/components/StatusGlyph.svelte'
  import IndeterminateBar from '@syncden/ui/components/IndeterminateBar.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import { client } from '../api/client'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { toneColor } from '@syncden/ui/components/tone'
  import { logWarn } from '../log'
  import { configStore, mutationTarget } from '../stores/config.svelte'
  import { daemonStore } from '../stores/daemon.svelte'
  import { issueActionLabel, issueShort, issueStore, type IssueAction } from '../stores/issues.svelte'
  import { navStore } from '../stores/nav.svelte'
  import { relayStore } from '../stores/relay.svelte'
  import { summaryStore } from '../stores/summary.svelte'
  import { formatSize } from '@syncden/ui/utils/format'
  import { fileCount, folderCount } from '../utils/folders'

  // Home's status card: the issue that needs the user, with its actions, or
  // what the app is doing. Other issues wait in the "Also" line; the facts
  // line under the divider counts what syncs.

  let content = $derived(issueStore.statusCard)
  let others = $derived(issueStore.otherIssues)

  // A picked issue that has cleared loses the focus, so a later issue of the
  // same kind does not take the card over a more urgent one.
  $effect(() => {
    const picked = navStore.focusedIssue
    if (picked && !issueStore.issues.some((issue) => issue.kind === picked)) navStore.focusedIssue = null
  })

  // A problem tints the border; the calm states keep the plain card.
  let border = $derived(
    content.tone === 'error' || content.tone === 'warning'
      ? `color-mix(in srgb, ${toneColor[content.tone]} 35%, transparent)`
      : undefined,
  )

  // "4 folders · 319 files · 283.5 MB": the configured folders, and every
  // folder's files and bytes once the summary has them.
  let facts = $derived.by((): string[] => {
    const folders = configStore.folders.length
    const parts = [folderCount(folders)]
    const totals = summaryStore.totals
    if (totals) {
      parts.push(fileCount(totals.files))
      parts.push(formatSize(totals.size))
    }
    return parts
  })

  function busy(action: IssueAction): boolean {
    switch (action.kind) {
      case 'relaunch':
        return daemonStore.relaunching
      case 'signInAgain':
        return relayStore.signingOut
      case 'resume':
        return action.ids.some((id) => configStore.isBusy(mutationTarget.folder(id)))
      case 'openConfigFile':
      case 'manageDevices':
      case 'managePlan':
      case 'showConnection':
      case 'showFiles':
      case 'showFolder':
        return false
    }
  }

  // The failure of the request the button sent: a sign-out's, or each
  // folder's resume, keyed by what failed (two folders can fail with the
  // same words). A native open's refusal is logged, not shown.
  function errors(action: IssueAction): { id: string; message: string }[] {
    switch (action.kind) {
      case 'signInAgain':
        return relayStore.signOutError ? [{ id: 'signOut', message: relayStore.signOutError }] : []
      case 'resume':
        return action.ids.flatMap((id) => {
          const message = configStore.mutationErrors[mutationTarget.folder(id)]
          return message ? [{ id, message }] : []
        })
      case 'openConfigFile':
      case 'relaunch':
      case 'manageDevices':
      case 'managePlan':
      case 'showConnection':
      case 'showFiles':
      case 'showFolder':
        return []
    }
  }

  async function perform(action: IssueAction) {
    switch (action.kind) {
      case 'openConfigFile':
        await client.openConfigFile().catch((err) => logWarn('statusCard.openConfigFile', err))
        return
      case 'relaunch':
        await daemonStore.relaunch()
        return
      case 'signInAgain':
        await relayStore.signOut()
        return
      case 'manageDevices':
        await client.openWebDashboard('devices').catch((err) => logWarn('statusCard.manageDevices', err))
        return
      case 'managePlan':
        await client.openWebDashboard('plan').catch((err) => logWarn('statusCard.managePlan', err))
        return
      case 'showConnection':
        navStore.go('settings')
        return
      case 'showFiles':
        navStore.push('syncDetails')
        return
      case 'showFolder':
        navStore.openFolder(action.id)
        return
      case 'resume':
        // One request per folder, each failing on its own.
        await configStore.setPaused(action.ids, false)
        return
    }
  }
</script>

<section class="card p-5 flex flex-col gap-3.5" style:border-color={border}>
  <div class="flex items-start gap-4">
    <StatusGlyph icon={content.icon} tone={content.tone} />
    <div class="min-w-0 flex-1 pt-0.5 flex flex-col gap-1.5">
      <h2 class="text-[21px] leading-tight font-semibold text-[var(--text-primary)]">{content.title}</h2>
      <p class="text-[13px] text-[var(--text-secondary)]">{content.body}</p>
      {#if content.detail}
        <p class="font-mono text-[11px] text-[var(--text-muted)] whitespace-pre-wrap break-all select-text">{content.detail}</p>
      {/if}
      {#each content.notes as note (note)}
        <p class="text-xs text-[var(--text-muted)]">{note}</p>
      {/each}
    </div>
    {#if content.action}
      {@const action = content.action}
      <div class="shrink-0 flex flex-col items-end gap-2 max-w-[280px]">
        <button type="button" onclick={() => perform(action)} disabled={busy(action)} class="btn btn-primary whitespace-nowrap">
          {issueActionLabel(action)}
        </button>
        {#if content.secondaryAction}
          {@const secondary = content.secondaryAction}
          <button type="button" onclick={() => perform(secondary)} disabled={busy(secondary)} class="btn btn-secondary whitespace-nowrap">
            {issueActionLabel(secondary)}
          </button>
        {/if}
        {#each errors(action) as error (error.id)}
          <InlineError message={error.message} />
        {/each}
      </div>
    {/if}
  </div>

  {#if content.showsProgress}
    <div class="pl-16 flex items-center gap-3">
      <div class="w-full max-w-[240px]"><IndeterminateBar /></div>
      <button type="button" onclick={() => navStore.push('syncDetails')} class="text-xs font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)]">
        {ContractCopy.homeDetails}
      </button>
    </div>
  {/if}

  {#if content.showsFacts || others.length > 0}
    <div class="border-t border-[var(--surface-border)]"></div>
    <div class="flex flex-col gap-2">
      {#if content.showsFacts}
        <p class="flex flex-wrap gap-x-1.5 text-[11px] tabular-nums text-[var(--text-muted)]">
          {#each facts as part, index (index)}
            {#if index > 0}<span class="text-[var(--text-faint)]">·</span>{/if}
            <span>{part}</span>
          {/each}
        </p>
      {/if}
      {#if others.length > 0}
        <p class="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs">
          <span class="text-[var(--text-faint)]">{ContractCopy.homeAlso}</span>
          {#each others as other, index (other.kind)}
            {#if index > 0}<span class="text-[var(--text-faint)]">·</span>{/if}
            <button
              type="button"
              onclick={() => (navStore.focusedIssue = other.kind)}
              class="font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            >
              {issueShort(other)}
            </button>
          {/each}
        </p>
      {/if}
    </div>
  {/if}
</section>
