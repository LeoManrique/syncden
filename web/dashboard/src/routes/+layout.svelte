<script lang="ts">
  import '../app.css'
  import type { Snippet } from 'svelte'
  import { onMount } from 'svelte'
  import { afterNavigate, goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { page } from '$app/state'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import Avatar from '@syncden/ui/web/Avatar.svelte'
  import Frame from '@syncden/ui/web/Frame.svelte'
  import SignInAgainDialog from '@syncden/ui/web/SignInAgainDialog.svelte'
  import { focusPageHeading } from '@syncden/ui/web/focus.ts'
  import { isUnder, type FramePlace } from '@syncden/ui/web/frame.ts'
  import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import SessionGate from '#lib/components/SessionGate.svelte'
  import { api } from '#lib/api.ts'
  import { appPath } from '#lib/appPaths.ts'
  import { RETURN_PARAM } from '#lib/returnPath.ts'
  import { accountSection, places } from '#lib/sections.ts'
  import { session } from '#lib/session.svelte.ts'

  // The sign-in page stands alone. Every other page, the not-found page
  // included, needs a session and sits in the frame; until the relay has
  // said who is signed in, the window holds the session gate.

  let { children }: { children: Snippet } = $props()

  let signInPage = $derived(page.route.id === '/sign-in')
  let path = $derived(appPath(page.url.pathname))
  let framePlaces: FramePlace[] = $derived(
    places.map((section) => ({
      href: resolve(section.path),
      title: section.title,
      icon: section.icon,
      current: isUnder(section.path, path),
    })),
  )
  let onAccount = $derived(isUnder(accountSection.path, path))

  onMount(() => {
    tickStore.init()
    void session.check()
  })

  // Without a session a page sends the person to sign in, carrying where
  // they were so the sign-in brings them back; after signing out themselves
  // they start again on Home.
  $effect(() => {
    if (signInPage || session.phase !== 'signedOut') return
    const query = session.signedOutByUser ? '' : `?${RETURN_PARAM}=${encodeURIComponent(path + page.url.search)}`
    void goto(resolve('/sign-in') + query, { replace: true })
  })

  // After a navigation inside the app, focus moves to the new page's
  // heading. The first load, and a change of only the query (a filter),
  // leave focus where it is.
  // (SvelteKit gives the first load a `from` whose url is null, whatever
  // its types say.)
  afterNavigate(({ type, from, to }) => {
    if (type !== 'enter' && from?.url?.pathname !== to?.url?.pathname) focusPageHeading()
  })
</script>

{#if signInPage}
  {@render children()}
{:else if session.phase === 'signedIn' && session.user}
  {@const user = session.user}
  <Frame brandHref={resolve('/')} places={framePlaces} {path}>
    {#snippet foot()}
      <!-- The signed-in person, a link to Account. -->
      <a
        href={resolve(accountSection.path)}
        aria-current={onAccount ? 'page' : undefined}
        title={accountSection.title}
        class="flex items-center gap-2.5 px-2 py-1.5 rounded-[8px] transition-colors
          {onAccount ? 'bg-[var(--accent-subtle)]' : 'hover:bg-[var(--surface-hover)]'}"
      >
        <Avatar {user} size={28} />
        <span class="min-w-0 flex flex-col">
          <span class="text-[13px] font-medium truncate {onAccount ? 'text-[var(--accent-primary)]' : 'text-[var(--text-primary)]'}">
            {user.name || user.email}
          </span>
          {#if user.name}
            <span class="text-[11px] text-[var(--text-muted)] truncate">{user.email}</span>
          {/if}
        </span>
      </a>
    {/snippet}
    {@render children()}
  </Frame>
  {#if recentSignIn.asking}
    <SignInAgainDialog
      account={user}
      googleClientId={async () => (await api.authConfig()).google_client_id}
      signIn={(idToken) => session.signIn(idToken)}
    />
  {/if}
{:else}
  <SessionGate />
{/if}
