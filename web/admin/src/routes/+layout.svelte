<script lang="ts">
  import '../app.css'
  import type { Snippet } from 'svelte'
  import { onMount } from 'svelte'
  import { afterNavigate } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { page } from '$app/state'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import Avatar from '@syncden/ui/web/Avatar.svelte'
  import CenteredCard from '@syncden/ui/web/CenteredCard.svelte'
  import Frame from '@syncden/ui/web/Frame.svelte'
  import Unreachable from '@syncden/ui/web/Unreachable.svelte'
  import { focusPageHeading } from '@syncden/ui/web/focus.ts'
  import { isUnder, type FramePlace } from '@syncden/ui/web/frame.ts'
  import { setSiteName } from '@syncden/ui/web/site.ts'
  import SignInAgainDialog from '@syncden/ui/web/SignInAgainDialog.svelte'
  import type { ApiError } from '@syncden/ui/web/http.ts'
  import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import { api } from '#lib/api.ts'
  import { sections } from '#lib/sections.ts'
  import { session } from '#lib/session.svelte.ts'

  // The console's frame, marked "Operator" so it is never taken for the
  // dashboard. The relay serves the console only with an operator's
  // session, so the first question here only learns who; until it is
  // answered, the window holds a spinner, or why it could not ask.

  let { children }: { children: Snippet } = $props()

  setSiteName('Syncden Operator')

  let path = $derived(page.url.pathname)
  let places: FramePlace[] = $derived(
    sections.map((section) => ({
      href: resolve(section.path),
      title: section.title,
      icon: section.icon,
      current: isUnder(section.path, path),
    })),
  )

  let signingOut = $state(false)
  let signOutFailed = $state(false)

  async function signOut() {
    signingOut = true
    signOutFailed = false
    try {
      await session.signOut()
    } catch {
      signOutFailed = true
      signingOut = false
    }
  }

  // Signing in again for a change that needs a recent sign-in: a new
  // session in place of the old one, then the session store learns it.
  async function signInAgain(idToken: string) {
    await api.signIn(idToken)
    await session.check()
  }

  function operatorRefusal(err: ApiError): string | null {
    return err.code === 'not_an_operator' ? 'This Google account can’t use the console.' : null
  }

  onMount(() => {
    tickStore.init()
    void session.check()
  })

  // After a navigation inside the console, focus moves to the new page's
  // heading. The first load, and a change of only the query (a filter),
  // leave focus where it is.
  // (SvelteKit gives the first load a `from` whose url is null, whatever
  // its types say.)
  afterNavigate(({ type, from, to }) => {
    if (type !== 'enter' && from?.url?.pathname !== to?.url?.pathname) focusPageHeading()
  })
</script>

{#if session.phase === 'signedIn' && session.operator}
  {@const operator = session.operator}
  <Frame brandHref={resolve('/')} badge="Operator" {places} {path}>
    {#snippet foot()}
      <div class="flex items-center gap-2.5 px-2 py-1.5">
        <Avatar user={operator} size={28} />
        <span class="flex-1 min-w-0 flex flex-col">
          <span class="text-[13px] font-medium text-[var(--text-primary)] truncate">{operator.name || operator.email}</span>
          {#if operator.name}
            <span class="text-[11px] text-[var(--text-muted)] truncate">{operator.email}</span>
          {/if}
        </span>
        <button
          type="button"
          class="w-8 h-8 shrink-0 flex items-center justify-center rounded-[8px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] transition-colors"
          aria-label="Sign out"
          title="Sign out"
          disabled={signingOut}
          onclick={signOut}
        >
          <Icon name="logout" class="w-4 h-4" />
        </button>
      </div>
      {#if signOutFailed}
        <p class="px-2 pb-1.5 text-[11px] text-[var(--status-error)]" role="alert">Couldn’t sign out. Try again.</p>
      {/if}
    {/snippet}
    {@render children()}
  </Frame>
  {#if recentSignIn.asking}
    <SignInAgainDialog
      account={operator}
      googleClientId={async () => (await api.authConfig()).google_client_id}
      signIn={signInAgain}
      refusalOf={operatorRefusal}
    />
  {/if}
{:else if session.phase === 'unreachable'}
  <CenteredCard>
    <Unreachable onRetry={() => void session.check()} />
  </CenteredCard>
{:else}
  <div class="min-h-dvh flex items-center justify-center bg-[var(--bg-primary)]" role="status">
    <Icon name="sync" class="w-6 h-6 animate-spin text-[var(--text-faint)]" />
    <span class="sr-only">Loading</span>
  </div>
{/if}
