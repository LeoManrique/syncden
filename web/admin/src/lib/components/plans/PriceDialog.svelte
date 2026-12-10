<script lang="ts">
  import { untrack } from 'svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import SegmentedPicker from '@syncden/ui/components/SegmentedPicker.svelte'
  import SheetContainer from '@syncden/ui/components/SheetContainer.svelte'
  import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import Field from '../Field.svelte'
  import { api, type ConsolePrice, type PlanAnswer } from '../../api.ts'
  import { dayAfter, dayOf, localMidnight, timeZone } from '../../dates.ts'
  import { amountOf, centsOf } from '../../plans.ts'
  import { fieldErrorsOf, refusalOf } from '../../write-errors.ts'

  // A price entry, added or edited: its currency, its monthly amount, and
  // when it takes effect, now or at midnight on a day ahead in the
  // operator's time zone, which the dialog names. People see an entry ahead
  // only once it takes effect; subscribers keep the price they pay. An
  // edited entry is one ahead, so it can only move to another day ahead.
  interface Props {
    planId: string
    planName: string
    currencies: string[]
    /** The entry to edit, or none to add one. */
    entry?: ConsolePrice
    onClose: () => void
    onSaved: (answer: PlanAnswer) => void
  }

  let { planId, planName, currencies, entry, onClose, onSaved }: Props = $props()

  // The entry and the first currency as the dialog opens: the form starts
  // from them once and is the operator's from then on.
  const editing = untrack(() => entry)
  const firstCurrency = untrack(() => currencies[0] ?? '')
  const tomorrow = dayAfter(new Date())
  // The day the edited entry starts on here. Left as it is, the entry keeps
  // its exact start, which another time zone's midnight would move.
  const editedDay = editing ? dayOf(new Date(editing.starts_at)) : ''

  let sheet: SheetContainer | undefined = $state()
  let currency = $state(editing?.currency ?? firstCurrency)
  let amount = $state(editing ? amountOf(editing.amount_cents) : '')
  let when = $state<'now' | 'day'>(editing ? 'day' : 'now')
  let day = $state(editing ? editedDay : tomorrow)
  let saving = $state(false)
  let error = $state<string | null>(null)
  let fieldErrors = $state<Record<string, string>>({})

  const zone = timeZone()

  async function save(event: SubmitEvent) {
    event.preventDefault()
    error = null
    fieldErrors = {}
    const cents = centsOf(amount)
    if (cents === null) {
      fieldErrors = { amount_cents: 'Enter the amount as money: 3, or 2.99.' }
      return
    }
    let startsAt = ''
    if (editing && day === editedDay) {
      startsAt = editing.starts_at
    } else if (when === 'day') {
      const start = localMidnight(day)
      if (!start || day < tomorrow) {
        fieldErrors = { starts_at: 'Pick a day ahead.' }
        return
      }
      startsAt = start.toISOString()
    }
    const sent = { currency, amount_cents: cents, starts_at: startsAt }
    saving = true
    try {
      const answer = await recentSignIn.run(() =>
        editing ? api.updatePrice(planId, editing.id, sent) : api.addPrice(planId, sent),
      )
      onSaved(answer)
      saving = false
      sheet?.close()
    } catch (err) {
      saving = false
      fieldErrors = fieldErrorsOf(err)
      error = refusalOf(err, 'save the price')
    }
  }
</script>

<SheetContainer
  bind:this={sheet}
  title={editing ? 'Edit price' : 'Add price'}
  subtitle={planName}
  busy={saving}
  {onClose}
>
  <form id="price-form" class="flex flex-col gap-4" onsubmit={save}>
    <div class="grid grid-cols-2 gap-3">
      <Field label="Currency" error={fieldErrors.currency}>
        {#snippet children({ id, describedBy, invalid })}
          <select {id} class="input" aria-describedby={describedBy} aria-invalid={invalid} disabled={saving || editing !== undefined} bind:value={currency}>
            {#each currencies as code (code)}
              <option value={code}>{code.toUpperCase()}</option>
            {/each}
          </select>
        {/snippet}
      </Field>
      <Field label="Monthly amount" error={fieldErrors.amount_cents}>
        {#snippet children({ id, describedBy, invalid })}
          <input
            {id}
            class="input tabular-nums"
            type="text"
            inputmode="decimal"
            autocomplete="off"
            placeholder="3.00"
            aria-describedby={describedBy} aria-invalid={invalid}
            disabled={saving}
            bind:value={amount}
          />
        {/snippet}
      </Field>
    </div>

    <div class="flex flex-col gap-2">
      <span id="price-when" class="text-[12px] text-[var(--text-muted)]">Takes effect</span>
      {#if !editing}
        <SegmentedPicker
          options={[
            { value: 'now', label: 'Now' },
            { value: 'day', label: 'On a day' },
          ]}
          role="radiogroup"
          labelledBy="price-when"
          disabled={saving}
          bind:selection={when}
        />
      {/if}
      {#if when === 'day'}
        <Field label="Day" hint="At midnight at the start of the day, {zone} time." error={fieldErrors.starts_at}>
          {#snippet children({ id, describedBy, invalid })}
            <input {id} class="input" type="date" min={tomorrow} aria-describedby={describedBy} aria-invalid={invalid} disabled={saving} bind:value={day} />
          {/snippet}
        </Field>
      {:else if fieldErrors.starts_at}
        <InlineError message={fieldErrors.starts_at} />
      {/if}
    </div>

    <p class="text-[12px] text-[var(--text-muted)]">
      People see a price ahead only once it takes effect. Subscribers keep the price they signed up at; moving them
      to a new price is done in Stripe.
    </p>
    {#if error}
      <InlineError message={error} />
    {/if}
  </form>
  {#snippet footer()}
    <button type="button" class="btn btn-ghost" disabled={saving} onclick={() => sheet?.close()}>Cancel</button>
    <button type="submit" form="price-form" class="btn btn-primary" disabled={saving}>
      {saving ? 'Saving…' : editing ? 'Save price' : 'Add price'}
    </button>
  {/snippet}
</SheetContainer>
