<script lang="ts">
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import Field from '#lib/components/Field.svelte'
  import PlanForm from '#lib/components/plans/PlanForm.svelte'
  import { api } from '#lib/api.ts'
  import { draftOf, planFieldsOf, readDraft, slugOf, type PlanDraft } from '#lib/plans.ts'
  import { sessionEnded } from '#lib/session.svelte.ts'
  import { fieldErrorsOf, refusalOf } from '#lib/write-errors.ts'

  // A new plan: its limits start as the Free plan's, and it starts hidden,
  // so it is listed only once it has a price. Its id is made from the name
  // until the operator edits it; it can't change once the plan is saved.
  // Created, it opens on its own page, where prices are added.

  const plans = new Loader(api.plans, sessionEnded)

  let draft = $state<PlanDraft | null>(null)
  let id = $state('')
  let idEdited = $state(false)
  let fieldErrors = $state<Record<string, string>>({})
  let creating = $state(false)
  let error = $state<string | null>(null)

  // Loads the plans and starts the form from Free's limits, on mount and on
  // a retry.
  async function open() {
    await plans.load()
    const free = plans.data?.plans.find((p) => p.free)
    if (free && !draft) draft = draftOf({ ...planFieldsOf(free), name: '', description: '', listed: false })
  }

  onMount(() => {
    void open()
  })

  // The id follows the name until the operator types one of their own.
  $effect(() => {
    if (draft && !idEdited) id = slugOf(draft.name)
  })

  async function create(event: SubmitEvent) {
    event.preventDefault()
    if (!draft) return
    const read = readDraft(draft)
    fieldErrors = {}
    error = null
    if (Object.keys(read.errors).length > 0) {
      error = 'Fix the fields above first.'
      return
    }
    creating = true
    try {
      const answer = await api.createPlan(id.trim(), read.fields)
      await goto(resolve('/plans/[id]', { id: answer.plan.id }))
    } catch (err) {
      creating = false
      fieldErrors = fieldErrorsOf(err)
      error = refusalOf(err, 'create the plan')
    }
  }
</script>

<PageColumn>
  <a href={resolve('/plans')} class="inline-flex items-center gap-1 text-[13px] text-[var(--accent-primary)] hover:underline">
    <Icon name="chevron-left" class="w-3.5 h-3.5" />
    Plans
  </a>
  <PageHeader title="New plan" description="It starts with the Free plan’s limits and hidden; add a price, then list it." />

  {#if plans.failure}
    <LoadFailed failure={plans.failure} what="The plans" onRetry={() => void open()} />
  {:else if plans.data && draft}
    <form class="card p-5 phone:p-4 flex flex-col gap-4" onsubmit={create}>
      <PlanForm bind:draft errors={fieldErrors} catalog={plans.data} disabled={creating} />
      <Field
        label="Id"
        hint="Made from the name; lower-case letters, digits and hyphens. It can’t change once the plan is created."
        error={fieldErrors.id}
      >
        {#snippet children({ id: inputId, describedBy, invalid })}
          <input
            id={inputId}
            class="input font-mono"
            type="text"
            maxlength="32"
            autocomplete="off"
            spellcheck="false"
            aria-describedby={describedBy} aria-invalid={invalid}
            disabled={creating}
            bind:value={id}
            oninput={() => (idEdited = true)}
          />
        {/snippet}
      </Field>
      {#if error}
        <InlineError message={error} />
      {/if}
      <div class="flex justify-end gap-2">
        <a href={resolve('/plans')} class="btn btn-ghost">Cancel</a>
        <button type="submit" class="btn btn-primary" disabled={creating}>{creating ? 'Creating…' : 'Create plan'}</button>
      </div>
    </form>
  {:else}
    <div class="card p-4 flex flex-col gap-3" role="status" aria-label="Loading">
      <Skeleton class="h-4 w-1/3" />
      <Skeleton class="h-4 w-2/3" />
    </div>
  {/if}
</PageColumn>
