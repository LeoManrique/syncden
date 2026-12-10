<script lang="ts">
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { page } from '$app/state'
  import BrandMark from '@syncden/ui/components/BrandMark.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import CenteredCard from '@syncden/ui/web/CenteredCard.svelte'
  import Unreachable from '@syncden/ui/web/Unreachable.svelte'
  import { api, ApiError } from '#lib/api.ts'
  import { appHref } from '#lib/appPaths.ts'
  import { renderGoogleButton } from '@syncden/ui/web/googleSignIn.ts'
  import { RETURN_PARAM, returnPath } from '#lib/returnPath.ts'
  import { session } from '#lib/session.svelte.ts'

  // Sign-in, on a page of its own: Google's button, then the relay checks the
  // ID token and opens a session. A person already signed in goes straight
  // on. Either way they land on the page that sent them here, or Home.

  // The slot Google's button is drawn into, and what the page is doing.
  let buttonSlot = $state<HTMLDivElement>()
  let phase = $state<'loading' | 'ready' | 'signingIn' | 'buttonFailed'>('loading')
  let error = $state<string | null>(null)

  // The router refuses a path it has no page for; a full load of it shows the
  // not-found page in the frame instead of leaving this page waiting.
  function goOn() {
    const href = appHref(returnPath(page.url.searchParams.get(RETURN_PARAM)))
    goto(href, { replace: true }).catch(() => location.replace(href))
  }

  async function showButton() {
    if (!buttonSlot) return
    phase = 'loading'
    error = null
    try {
      const config = await api.authConfig()
      await renderGoogleButton(buttonSlot, config.google_client_id, signIn)
      phase = 'ready'
    } catch (err) {
      console.warn('Google sign-in did not start:', err)
      phase = 'buttonFailed'
    }
  }

  async function signIn(idToken: string) {
    phase = 'signingIn'
    error = null
    try {
      await session.signIn(idToken)
      goOn()
    } catch (err) {
      error =
        err instanceof ApiError && err.unreachable
          ? 'Couldn’t reach Syncden. Check your connection and try again.'
          : 'Syncden couldn’t confirm this Google sign-in. Try again.'
      phase = 'ready'
    }
  }

  async function start() {
    await session.check()
    if (session.phase === 'signedIn') goOn()
    else if (session.phase === 'signedOut') await showButton()
  }

  async function retry() {
    await session.retry()
    await start()
  }

  onMount(() => {
    void start()
  })
</script>

<svelte:head>
  <title>Sign in · Syncden</title>
</svelte:head>

<CenteredCard>
  {#if session.phase === 'unreachable'}
    <Unreachable onRetry={() => void retry()} />
  {:else}
    <BrandMark size={48} />
    <h1 class="text-[21px] font-semibold text-[var(--text-primary)]">Sign in to Syncden</h1>
    {#if session.accountDeleted}
      <p class="text-[13px] text-[var(--text-secondary)]" role="status">
        Your account was deleted. Signing in again starts a new, empty one.
      </p>
    {:else}
      <p class="text-[13px] text-[var(--text-muted)]">Manage your devices, folders and plan.</p>
    {/if}

    <!-- Google draws its button here; it keeps its size while the page waits
         or signs in, so nothing moves. -->
    <div class="relative w-full min-h-[44px] mt-1.5 flex flex-col items-center justify-center gap-2">
      <div
        bind:this={buttonSlot}
        class="w-full flex justify-center {phase === 'buttonFailed' ? 'hidden' : phase === 'ready' ? '' : 'invisible'}"
      ></div>
      {#if phase === 'loading' || phase === 'signingIn'}
        <div class="absolute inset-0 flex items-center justify-center gap-2 text-[13px] text-[var(--text-muted)]" role="status">
          <Icon name="sync" class="w-4 h-4 animate-spin" />
          {phase === 'signingIn' ? 'Signing in…' : 'Loading…'}
        </div>
      {:else if phase === 'buttonFailed'}
        <p class="text-xs text-[var(--status-error)]" role="alert">Google sign-in didn’t load.</p>
        <button type="button" class="btn btn-secondary" onclick={() => void showButton()}>Try again</button>
      {/if}
    </div>

    {#if error}
      <p class="text-xs text-[var(--status-error)]" role="alert">{error}</p>
    {/if}
  {/if}
</CenteredCard>
