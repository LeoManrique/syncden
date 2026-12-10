<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SegmentedPicker from '@syncden/ui/components/SegmentedPicker.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import Field from '../Field.svelte'
  import { api, type ConsoleUser, type PlanRef } from '../../api.ts'
  import { dayAfter, dayOf, localMidnight, timeZone } from '../../dates.ts'
  import { fieldErrorsOf, refusalOf } from '../../write-errors.ts'

  // An override of an account's plan: the plan, why, and optionally the day
  // it ends, at midnight in the operator's time zone. It takes precedence
  // over the plan the Stripe subscription gives, and changes nothing in
  // Stripe: the subscription bills as before. A new override replaces the
  // one the account has.
  interface Props {
    user: ConsoleUser
    onClose: () => void
    onSaved: (user: ConsoleUser) => void
  }

  let { user, onClose, onSaved }: Props = $props()

  const current = untrack(() => user.override)
  const tomorrow = dayAfter(new Date())
  const zone = timeZone()

  let sheet: SheetContainer | undefined = $state()
  let plans = $state<PlanRef[] | null>(null)
  let plansFailed = $state(false)
  let planId = $state(current?.plan.id ?? '')
  let reason = $state(current?.reason ?? '')
  let ends = $state<'never' | 'day'>(current?.until ? 'day' : 'never')
  let day = $state(current?.until ? dayOf(new Date(current.until)) : tomorrow)
  let saving = $state(false)
  let error = $state<string | null>(null)
  let fieldErrors = $state<Record<string, string>>({})

  async function loadPlans() {
    plansFailed = false
    try {
      const answer = await api.plans()
      plans = answer.plans.filter((p) => !p.retired).map((p) => ({ id: p.id, name: p.name }))
      // A retired plan can't be granted again, so an override on one starts
      // the choice over.
      if (!plans.some((p) => p.id === planId)) planId = plans[0]?.id ?? ''
    } catch {
      plansFailed = true
    }
  }

  async function save(event: SubmitEvent) {
    event.preventDefault()
    error = null
    fieldErrors = {}
    let until = ''
    if (ends === 'day') {
      const end = localMidnight(day)
      if (!end || day < tomorrow) {
        fieldErrors = { until: 'Pick a day ahead.' }
        return
      }
      until = end.toISOString()
    }
    saving = true
    try {
      const answer = await api.setOverride(user.id, { plan_id: planId, reason: reason.trim(), until })
      saving = false
      onSaved(answer)
      sheet?.close()
    } catch (err) {
      saving = false
      fieldErrors = fieldErrorsOf(err)
      error = refusalOf(err, 'set the override')
    }
  }

  onMount(() => {
    void loadPlans()
  })
</script>

<SheetContainer bind:this={sheet} title={current ? 'Change the override' : 'Override the plan'} subtitle={user.email} busy={saving} {onClose}>
  <form id="override-form" class="flex flex-col gap-4" onsubmit={save}>
    <p class="text-[13px] text-[var(--text-secondary)]">
      The override takes precedence over the plan the Stripe subscription gives ({user.subscription_plan.name}). Stripe
      is not changed: the subscription bills as before.
    </p>
    <Field label="Plan" error={fieldErrors.plan_id}>
      {#snippet children({ id, describedBy, invalid })}
        <select {id} class="input" aria-describedby={describedBy} aria-invalid={invalid} disabled={saving || plans === null} bind:value={planId}>
          {#each plans ?? [] as plan (plan.id)}
            <option value={plan.id}>{plan.name}</option>
          {/each}
        </select>
        {#if plansFailed}
          <div class="flex items-center gap-2">
            <InlineError message="The plans couldn’t be loaded." />
            <button type="button" class="btn btn-secondary" onclick={() => void loadPlans()}>Try again</button>
          </div>
        {/if}
      {/snippet}
    </Field>
    <Field label="Reason" hint="Kept with the override and in the audit log." error={fieldErrors.reason}>
      {#snippet children({ id, describedBy, invalid })}
        <textarea {id} class="input min-h-[72px] resize-y" maxlength="500" aria-describedby={describedBy} aria-invalid={invalid} disabled={saving} bind:value={reason}></textarea>
      {/snippet}
    </Field>
    <div class="flex flex-col gap-2">
      <span id="override-ends" class="text-[12px] text-[var(--text-muted)]">Ends</span>
      <SegmentedPicker
        options={[
          { value: 'never', label: 'No end' },
          { value: 'day', label: 'On a day' },
        ]}
        role="radiogroup"
        labelledBy="override-ends"
        disabled={saving}
        bind:selection={ends}
      />
      {#if ends === 'day'}
        <Field label="Day" hint="At midnight at the start of the day, {zone} time." error={fieldErrors.until}>
          {#snippet children({ id, describedBy, invalid })}
            <input {id} class="input" type="date" min={tomorrow} aria-describedby={describedBy} aria-invalid={invalid} disabled={saving} bind:value={day} />
          {/snippet}
        </Field>
      {:else if fieldErrors.until}
        <InlineError message={fieldErrors.until} />
      {/if}
    </div>
    {#if error}
      <InlineError message={error} />
    {/if}
  </form>
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" disabled={saving} onclick={() => sheet?.close()}>Cancel</button>
    <button type="submit" form="override-form" class="btn btn-primary" disabled={saving || !planId}>
      {saving ? 'Saving…' : 'Save override'}
    </button>
  {/snippet}
</SheetContainer>
