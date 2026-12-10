<script lang="ts">
  import { confirmsDeletion } from '@syncden/ui/account/deletion.ts'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import { SignInDeclined } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import { ApiError } from '../../api.ts'
  import { deletionRefusal } from '../../accountDeletion.ts'
  import { session } from '../../session.svelte.ts'

  // Delete account, confirmed by typing the account's email: what is deleted
  // and what stays, then the deletion. Once it is done the frame's gate
  // takes the person to the sign-in page, which says the account was
  // deleted. A sign-in it asks for and the person declines leaves the sheet
  // as it was. The host mounts it per use and unmounts it on close.
  let { email, onClose }: { email: string; onClose: () => void } = $props()

  let sheet: SheetContainer | undefined = $state()
  let typed = $state('')
  let deleting = $state(false)
  let error = $state<string | null>(null)
  const fieldId = $props.id()

  const confirmed = $derived(confirmsDeletion(typed, email))

  async function deleteAccount() {
    if (!confirmed) return
    deleting = true
    error = null
    try {
      await session.deleteAccount(typed)
    } catch (err) {
      deleting = false
      if (err instanceof SignInDeclined) return
      if (err instanceof ApiError && err.status === 401) return
      error = deletionRefusal(err)
    }
  }
</script>

<SheetContainer bind:this={sheet} title="Delete your account?" busy={deleting} {onClose}>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Everything Syncden keeps for this account is deleted for good: its folders, every file, older version and deleted
    file stored with Syncden, and its devices, which are signed out the next time they connect.
  </p>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Your subscription is canceled at once, with no refund for the time left. The files on your devices stay on them.
  </p>
  <form
    class="flex flex-col gap-1"
    onsubmit={(e) => {
      e.preventDefault()
      void deleteAccount()
    }}
  >
    <label for={fieldId} class="text-[12px] text-[var(--text-muted)]">Type <strong>{email}</strong> to confirm</label>
    <input
      id={fieldId}
      class="input"
      type="email"
      autocomplete="off"
      spellcheck="false"
      disabled={deleting}
      bind:value={typed}
    />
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
