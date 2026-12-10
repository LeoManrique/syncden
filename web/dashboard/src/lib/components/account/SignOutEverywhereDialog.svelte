<script lang="ts">
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import { SignInDeclined } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import { ApiError } from '../../api.ts'
  import { session } from '../../session.svelte.ts'

  // Sign out everywhere, confirmed: what happens to the devices and to this
  // page, then the sign-out. Once it is done the frame's gate takes the
  // person to the sign-in page. A sign-in it asks for and the person
  // declines leaves the sheet as it was. The host mounts it per use and
  // unmounts it on close.
  let { onClose }: { onClose: () => void } = $props()

  let sheet: SheetContainer | undefined = $state()
  let signingOut = $state(false)
  let error = $state<string | null>(null)

  async function signOutEverywhere() {
    signingOut = true
    error = null
    try {
      await session.signOutEverywhere()
    } catch (err) {
      signingOut = false
      if (err instanceof SignInDeclined) return
      if (err instanceof ApiError && err.status === 401) return
      error =
        err instanceof ApiError && err.unreachable
          ? 'Couldn’t reach Syncden. Check your connection and try again.'
          : 'Couldn’t sign out everywhere. Try again.'
    }
  }
</script>

<SheetContainer bind:this={sheet} title="Sign out everywhere?" busy={signingOut} {onClose}>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Every device on your account is signed out the next time it connects, and stops syncing. Their files stay on them.
    Signing in on a device again adds it back.
  </p>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Syncden keeps your folders for 7 days, then deletes its copy of each one no device syncs again by then.
  </p>
  <p class="text-[13px] text-[var(--text-secondary)]">You’re signed out of this browser and every other one too.</p>
  {#if error}
    <InlineError message={error} />
  {/if}
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" onclick={() => sheet?.close()} disabled={signingOut}>Cancel</button>
    <button type="button" class="btn btn-danger" onclick={signOutEverywhere} disabled={signingOut}>
      {signingOut ? 'Signing out…' : 'Sign out everywhere'}
    </button>
  {/snippet}
</SheetContainer>
