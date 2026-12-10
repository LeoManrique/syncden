<script lang="ts">
  import { onMount } from 'svelte'
  import Icon from '../components/Icon.svelte'
  import InlineError from '../components/InlineError.svelte'
  import SheetContainer from '../components/SheetContainer.svelte'
  import { renderGoogleButton } from './googleSignIn.ts'
  import { ApiError } from './http.ts'
  import { subjectOf } from './idToken.ts'
  import type { Person } from './person.ts'
  import { recentSignIn } from './recentSignIn.svelte.ts'

  // Sign in again, in place, for a change that needs a recent sign-in: a new
  // session replaces the old one and the change is sent again. Only the
  // signed-in account may sign in here. Closing or unmounting it sends nothing.
  interface Props {
    /** The account signed in now, the only one the sign-in may be for. */
    account: Person & { id: string }
    /** The Google client the app's sign-in draws its button with. */
    googleClientId: () => Promise<string>
    /** Signs in with Google's ID token and sets the app's session to it. */
    signIn: (idToken: string) => Promise<void>
    /** What the app says for a refusal of its own; null for the shared wording. */
    refusalOf?: (err: ApiError) => string | null
  }

  let { account, googleClientId, signIn, refusalOf = () => null }: Props = $props()

  let sheet: SheetContainer | undefined = $state()
  let buttonSlot = $state<HTMLDivElement>()
  let phase = $state<'loading' | 'ready' | 'signingIn' | 'buttonFailed'>('loading')
  let error = $state<string | null>(null)
  let signedIn = false

  async function drawButton() {
    phase = 'loading'
    error = null
    try {
      const clientId = await googleClientId()
      if (!buttonSlot) return
      await renderGoogleButton(buttonSlot, clientId, (idToken) => void signInAgain(idToken))
      phase = 'ready'
    } catch (err) {
      console.warn('Google sign-in did not start:', err)
      phase = 'buttonFailed'
    }
  }

  async function signInAgain(idToken: string) {
    if (subjectOf(idToken) !== account.id) {
      error = `This change is for ${account.email}. Sign in with that Google account.`
      return
    }
    phase = 'signingIn'
    error = null
    try {
      await signIn(idToken)
    } catch (err) {
      phase = 'ready'
      error = messageFor(err)
      return
    }
    signedIn = true
    sheet?.close()
  }

  function messageFor(err: unknown): string {
    if (!(err instanceof ApiError) || err.unreachable) return 'Couldn’t reach Syncden. Check your connection and try again.'
    const own = refusalOf(err)
    if (own) return own
    if (err.status === 429) return 'Too many sign-in attempts. Wait a minute, then try again.'
    return 'Syncden couldn’t confirm this Google sign-in. Try again.'
  }

  onMount(() => {
    void drawButton()
    return () => {
      if (recentSignIn.asking) recentSignIn.answer(signedIn)
    }
  })
</script>

<SheetContainer bind:this={sheet} title="Sign in again" busy={phase === 'signingIn'} onClose={() => recentSignIn.answer(signedIn)}>
  <p class="text-[13px] text-[var(--text-secondary)]">
    This change needs a recent sign-in. Sign in with Google again as {account.email}, and it is sent once you have. Nothing you entered is lost.
  </p>
  <div class="relative min-h-[44px] flex flex-col items-center justify-center gap-2">
    <div bind:this={buttonSlot} class="w-full flex justify-center" class:invisible={phase !== 'ready'}></div>
    {#if phase === 'loading' || phase === 'signingIn'}
      <div class="absolute inset-0 flex items-center justify-center" role="status">
        <Icon name="sync" class="w-5 h-5 animate-spin text-[var(--text-faint)]" />
        <span class="sr-only">{phase === 'signingIn' ? 'Signing in' : 'Loading'}</span>
      </div>
    {:else if phase === 'buttonFailed'}
      <div class="absolute inset-0 flex flex-col items-center justify-center gap-2">
        <p class="text-[12px] text-[var(--status-error)]" role="alert">Google sign-in didn’t load.</p>
        <button type="button" class="btn btn-secondary" onclick={() => void drawButton()}>Try again</button>
      </div>
    {/if}
  </div>
  {#if error}
    <InlineError message={error} />
  {/if}
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" disabled={phase === 'signingIn'} onclick={() => sheet?.close()}>Cancel</button>
  {/snippet}
</SheetContainer>
