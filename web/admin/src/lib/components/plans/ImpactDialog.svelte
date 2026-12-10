<script lang="ts">
  import { onMount } from 'svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import { api, type PlanCatalog, type PlanFields } from '../../api.ts'
  import { impactLines } from '../../plans.ts'
  import { refusalOf } from '../../write-errors.ts'

  // Lower limits, confirmed: how many accounts are on the plan and how many
  // would be over each lowered limit, counted from what they store now.
  interface Props {
    planId: string
    before: PlanFields
    after: PlanFields
    /** The relay's caps, which decide the limits in force. */
    caps: PlanCatalog
    onClose: () => void
    onConfirm: () => void
  }

  let { planId, before, after, caps, onClose, onConfirm }: Props = $props()

  let sheet: SheetContainer | undefined = $state()
  let lines = $state<string[] | null>(null)
  let error = $state<string | null>(null)

  async function count() {
    error = null
    try {
      const { storage_bytes, max_devices, max_file_size, max_versions } = after
      const impact = await api.planImpact(planId, { storage_bytes, max_devices, max_file_size, max_versions })
      lines = impactLines(impact, before, after, caps)
    } catch (err) {
      error = refusalOf(err, 'count the accounts on the plan')
    }
  }

  function confirm() {
    onConfirm()
    sheet?.close()
  }

  onMount(() => {
    void count()
  })
</script>

<SheetContainer bind:this={sheet} title="Lower this plan’s limits?" {onClose}>
  {#if lines}
    <ul class="flex flex-col gap-1 text-[13px] text-[var(--text-secondary)]">
      {#each lines as line (line)}
        <li>{line}</li>
      {/each}
    </ul>
    <p class="text-[13px] text-[var(--text-secondary)]">
      An account over the storage, device or file limit keeps what it has, but can’t add more past it. Older versions
      past a lower count are removed the next time each file changes.
    </p>
  {:else if error}
    <InlineError message={error} />
    <button type="button" class="btn btn-secondary self-start" onclick={() => void count()}>Try again</button>
  {:else}
    <div class="flex flex-col gap-2" role="status" aria-label="Counting the accounts">
      <Skeleton class="h-4 w-2/3" />
      <Skeleton class="h-4 w-1/2" />
    </div>
  {/if}
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" onclick={() => sheet?.close()}>Cancel</button>
    <button type="button" class="btn btn-primary" disabled={lines === null} onclick={confirm}>Save changes</button>
  {/snippet}
</SheetContainer>
