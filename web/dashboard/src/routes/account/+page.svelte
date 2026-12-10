<script lang="ts">
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import Avatar from '@syncden/ui/web/Avatar.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import DeleteAccountDialog from '#lib/components/account/DeleteAccountDialog.svelte'
  import SignOutEverywhereDialog from '#lib/components/account/SignOutEverywhereDialog.svelte'
  import { session } from '#lib/session.svelte.ts'

  // Who is signed in, Sign out, Sign out everywhere and Delete account. The
  // frame's gate takes the person to the sign-in page once the session has
  // ended.

  let signingOut = $state(false)
  let error = $state<string | null>(null)
  let confirmingEverywhere = $state(false)
  let confirmingDeletion = $state(false)

  async function signOut() {
    signingOut = true
    error = null
    try {
      await session.signOut()
    } catch {
      error = 'Couldn’t sign out. Check your connection and try again.'
      signingOut = false
    }
  }
</script>

<PageColumn>
  <PageHeader title="Account" />
  {#if session.user}
    {@const user = session.user}
    <section class="card p-4 flex flex-col gap-4">
      <div class="flex items-center gap-3 min-w-0">
        <Avatar {user} size={44} />
        <div class="min-w-0 flex flex-col">
          {#if user.name}
            <span class="text-[15px] font-semibold text-[var(--text-primary)] truncate">{user.name}</span>
          {/if}
          <span class="text-[13px] text-[var(--text-secondary)] truncate">{user.email}</span>
          <span class="text-[11px] text-[var(--text-muted)]">Signed in with Google</span>
        </div>
      </div>
      <div class="flex flex-col items-start gap-2">
        <button type="button" class="btn btn-secondary" onclick={signOut} disabled={signingOut}>
          <Icon name="logout" class="w-3.5 h-3.5" />
          Sign out
        </button>
        {#if error}
          <InlineError message={error} />
        {/if}
      </div>
    </section>
    <section class="card p-4 flex flex-col items-start gap-3">
      <div class="flex flex-col gap-1">
        <h2 class="text-[15px] font-semibold text-[var(--text-primary)]">Sign out everywhere</h2>
        <p class="text-[13px] text-[var(--text-secondary)]">
          Signs out every device on your account and every browser, this one included. Use it if a device is lost or
          someone else might be signed in.
        </p>
      </div>
      <button type="button" class="btn btn-secondary" onclick={() => (confirmingEverywhere = true)}>
        Sign out everywhere…
      </button>
    </section>
    <section class="card p-4 flex flex-col items-start gap-3">
      <div class="flex flex-col gap-1">
        <h2 class="text-[15px] font-semibold text-[var(--text-primary)]">Delete account</h2>
        <p class="text-[13px] text-[var(--text-secondary)]">
          Deletes your folders, files and devices from Syncden for good and cancels your subscription. The files on your
          devices stay on them.
        </p>
      </div>
      <button type="button" class="btn btn-danger" onclick={() => (confirmingDeletion = true)}>Delete account…</button>
    </section>
  {/if}
</PageColumn>

{#if confirmingEverywhere}
  <SignOutEverywhereDialog onClose={() => (confirmingEverywhere = false)} />
{/if}
{#if confirmingDeletion && session.user}
  <DeleteAccountDialog email={session.user.email} onClose={() => (confirmingDeletion = false)} />
{/if}
