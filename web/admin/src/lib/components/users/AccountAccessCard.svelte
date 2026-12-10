<script lang="ts">
  import { tick } from 'svelte'
  import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import { refocusIfLost } from '@syncden/ui/web/focus.ts'
  import { pluralize } from '@syncden/ui/utils/format'
  import ConfirmDialog from '../ConfirmDialog.svelte'
  import DeleteAccountDialog from './DeleteAccountDialog.svelte'
  import { api, type ConsoleUser } from '../../api.ts'

  // The account's access, as its own Account page offers it: sign it out of
  // every device and browser, or delete it. Both need a recent sign-in and
  // are recorded in the audit log. `onSignedOut` hands over how many devices
  // were signed out, for the page to read the account again.
  interface Props {
    user: ConsoleUser
    onSignedOut: (devices: number) => void
  }

  let { user, onSignedOut }: Props = $props()

  let signingOut = $state(false)
  let deleting = $state(false)

  function closed(close: () => void) {
    close()
    void tick().then(refocusIfLost)
  }
</script>

<section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="access-title">
  <h2 id="access-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Account access</h2>
  <p class="text-[13px] text-[var(--text-secondary)]">
    Signing out everywhere removes every device and ends every browser session, the console’s included. Each device
    stays out until the account signs it in again.
  </p>
  <div class="flex flex-wrap gap-2">
    <button type="button" class="btn btn-secondary" onclick={() => (signingOut = true)}>Sign out everywhere…</button>
    <button type="button" class="btn btn-danger" onclick={() => (deleting = true)}>Delete account…</button>
  </div>
</section>

{#if signingOut}
  <ConfirmDialog
    title="Sign out everywhere?"
    subtitle={user.email}
    confirmLabel="Sign out everywhere"
    busyLabel="Signing out…"
    doing="sign the account out everywhere"
    danger
    change={() => recentSignIn.run(() => api.signOutEverywhere(user.id))}
    onDone={(answer) => onSignedOut(answer.devices_signed_out)}
    onClose={() => closed(() => (signingOut = false))}
  >
    <p class="text-[13px] text-[var(--text-secondary)]">
      {pluralize(user.devices.length, 'device')} and every browser signed in to the account are signed out. Its plan stays
      as it is. Syncden keeps its folders for 7 days, then deletes its copy of each one no device syncs again by then.
    </p>
  </ConfirmDialog>
{/if}

{#if deleting}
  <DeleteAccountDialog {user} onClose={() => closed(() => (deleting = false))} />
{/if}
