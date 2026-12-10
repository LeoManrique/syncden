<script lang="ts">
  import { goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { confirmsDeletion } from '@syncden/ui/account/deletion.ts'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import Field from '../Field.svelte'
  import { api, type ConsoleUser } from '../../api.ts'
  import { fieldErrorsOf, refusalOf } from '../../write-errors.ts'

  // Delete account from the console, confirmed by typing the account's
  // email, as its own Account page asks: the same deletion, recorded in the
  // audit log under the operator. Once it is done the page goes to the
  // users list, since the account is gone. The host mounts it per use and
  // unmounts it on close.
  let { user, onClose }: { user: ConsoleUser; onClose: () => void } = $props()

  let sheet: SheetContainer | undefined = $state()
  let typed = $state('')
  let deleting = $state(false)
  let error = $state<string | null>(null)
  let fieldError = $state<string | undefined>()

  const confirmed = $derived(confirmsDeletion(typed, user.email))

  async function deleteAccount() {
    if (!confirmed) return
    deleting = true
    error = null
    fieldError = undefined
    try {
      await recentSignIn.run(() => api.deleteAccount(user.id, typed))
      await goto(resolve('/users'))
    } catch (err) {
      deleting = false
      fieldError = fieldErrorsOf(err).email
      error = fieldError ? null : refusalOf(err, 'delete the account')
    }
  }
</script>

<SheetContainer bind:this={sheet} title="Delete this account?" subtitle={user.email} busy={deleting} {onClose}>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Everything Syncden keeps for the account is deleted for good: its folders, every file, older version and deleted file
    stored with Syncden, and its devices, which are signed out the next time they connect.
  </p>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Its Stripe customer is deleted, which cancels its subscription at once with no refund. The files on its devices stay
    on them, and signing in again starts a new, empty account.
  </p>
  <form
    onsubmit={(e) => {
      e.preventDefault()
      void deleteAccount()
    }}
  >
    <Field label="Type {user.email} to confirm" error={fieldError}>
      {#snippet children({ id, describedBy, invalid })}
        <input
          {id}
          class="input"
          type="email"
          autocomplete="off"
          spellcheck="false"
          aria-describedby={describedBy}
          aria-invalid={invalid}
          disabled={deleting}
          bind:value={typed}
        />
      {/snippet}
    </Field>
  </form>
  {#if error}
    <InlineError message={error} />
  {/if}
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" onclick={() => sheet?.close()} disabled={deleting}>Cancel</button>
    <button type="button" class="btn btn-danger" onclick={deleteAccount} disabled={deleting || !confirmed}>
      {deleting ? 'Deleting…' : 'Delete account'}
    </button>
  {/snippet}
</SheetContainer>
