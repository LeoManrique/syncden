<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { beforeNavigate } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { pluralize } from '@syncden/ui/utils/format'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { refocusIfLost } from '@syncden/ui/web/focus.ts'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import { recentSignIn } from '@syncden/ui/web/recentSignIn.svelte.ts'
  import ConfirmDialog from '../ConfirmDialog.svelte'
  import CopyValue from '../CopyValue.svelte'
  import ImpactDialog from './ImpactDialog.svelte'
  import PlanForm from './PlanForm.svelte'
  import PriceDialog from './PriceDialog.svelte'
  import PriceTimelines from './PriceTimelines.svelte'
  import SaveBar from './SaveBar.svelte'
  import { api, type ConsolePrice, type PlanAnswer, type PlanFields } from '../../api.ts'
  import { formatDay } from '../../dates.ts'
  import { draftOf, lowersAnyLimit, planChanges, planFieldsOf, planSummary, readDraft, type PlanDraft } from '../../plans.ts'
  import { session, sessionEnded } from '../../session.svelte.ts'
  import { fieldErrorsOf, refusalOf } from '../../write-errors.ts'

  // One plan's page: its limits in units, saved through a bar that lists the
  // changes (and, when a limit goes down, a confirmation that counts the
  // accounts it puts over); its price timelines; and Retire. The route
  // mounts one per plan id.
  let { planId }: { planId: string } = $props()

  const plan = new Loader(() => api.plan(planId), sessionEnded)

  let draft = $state<PlanDraft | null>(null)
  let fieldErrors = $state<Record<string, string>>({})
  let saving = $state(false)
  let saveError = $state<string | null>(null)
  let notice = $state('')

  // The open dialog, if any.
  let confirmingLimits = $state<PlanFields | null>(null)
  let pricing = $state<{ entry?: ConsolePrice } | null>(null)
  let deleting = $state<ConsolePrice | null>(null)
  let retiring = $state(false)

  let saved = $derived(plan.data ? planFieldsOf(plan.data.plan) : null)
  let read = $derived(draft ? readDraft(draft) : null)
  // A change whose field does not parse is left out of the bar; the field
  // itself says what is wrong.
  let changes = $derived(saved && read ? planChanges(saved, read.fields).filter((c) => !(c.key in read.errors)) : [])
  // Unsaved: a value that differs from the plan's, or a field that doesn't
  // parse. "100.0 GB" for "100 GB" is no change.
  let dirty = $derived(changes.length > 0 || (read !== null && Object.keys(read.errors).length > 0))

  // Loads the plan and starts the form from it, on mount and on a retry.
  async function open() {
    await plan.load()
    if (plan.data && !draft) draft = draftOf(planFieldsOf(plan.data.plan))
  }

  onMount(() => {
    void open()
  })

  // Leaving with unsaved changes asks first, unless the session ended and
  // the console is leaving for the sign-in page.
  beforeNavigate(({ cancel, type }) => {
    if (!dirty || session.phase === 'signedOut') return
    if (type === 'leave') {
      cancel()
      return
    }
    if (!confirm('Leave this plan? Your unsaved changes will be lost.')) cancel()
  })

  // A write's answer: the plan as it now is. A save of the limits starts the
  // form over from it; a price change or a retirement keeps the form.
  function take(answer: PlanAnswer, resetForm: boolean) {
    plan.set(answer)
    if (resetForm) {
      draft = draftOf(planFieldsOf(answer.plan))
      fieldErrors = {}
      saveError = null
    }
  }

  // A dialog closed: when its action removed the control that opened it (a
  // retired plan's Retire, a deleted price's row), focus goes to the heading.
  function dialogClosed() {
    void tick().then(refocusIfLost)
  }

  function discard() {
    if (saved) draft = draftOf(saved)
    fieldErrors = {}
    saveError = null
  }

  function requestSave() {
    if (!saved || !read) return
    saveError = null
    if (Object.keys(read.errors).length > 0) {
      saveError = 'Fix the fields above first.'
      return
    }
    if (plan.data && lowersAnyLimit(saved, read.fields, plan.data)) {
      confirmingLimits = read.fields
      return
    }
    void save(read.fields)
  }

  async function save(fields: PlanFields) {
    saving = true
    saveError = null
    fieldErrors = {}
    notice = ''
    try {
      take(await api.updatePlan(planId, fields), true)
      notice = 'The plan was saved.'
    } catch (err) {
      fieldErrors = fieldErrorsOf(err)
      saveError = refusalOf(err, 'save the plan')
    } finally {
      saving = false
    }
  }
</script>

<p class="sr-only" role="status">{notice}</p>

{#if plan.failure}
  <LoadFailed
    failure={plan.failure}
    what="This plan"
    notFoundDescription="There is no plan with this id."
    onRetry={() => void open()}
  >
    {#snippet notFound()}
      <a href={resolve('/plans')} class="btn btn-secondary mt-4">See the plans</a>
    {/snippet}
  </LoadFailed>
{:else if plan.data && draft}
  {@const data = plan.data}
  {@const p = data.plan}
  <PageHeader title={p.name} description={planSummary(p)} />

  <div class="flex flex-wrap items-center gap-2 text-[12px] text-[var(--text-secondary)]">
    {#if p.retired}
      <span class="badge badge-neutral">Retired</span>
    {:else if p.listed}
      <span class="badge badge-success">For sale</span>
    {:else}
      <span class="badge badge-neutral">Hidden</span>
    {/if}
    <span>{pluralize(p.users, 'account')} on it{p.free ? '' : `, ${p.subscribers} paying`}</span>
  </div>

  {#if p.free}
    <p class="text-[13px] text-[var(--text-secondary)]">
      Free is the plan of every account without a subscription, and of every subscription that ends. It has no price
      and can’t be retired.
    </p>
  {/if}

  <section class="card p-5 phone:p-4 flex flex-col gap-4" aria-labelledby="limits-title">
    <h2 id="limits-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Name and limits</h2>
    <PlanForm bind:draft errors={fieldErrors} catalog={data} disabled={saving} />
  </section>

  {#if dirty}
    <SaveBar {changes} {saving} error={saveError} onDiscard={discard} onSave={requestSave} />
  {/if}

  {#if !p.free}
    <PriceTimelines
      plan={p}
      currencies={data.currencies}
      onAdd={() => (pricing = {})}
      onEdit={(entry) => (pricing = { entry })}
      onDelete={(entry) => (deleting = entry)}
    />

    {#if !p.retired}
      <section class="card p-5 phone:p-4 flex flex-col gap-3" aria-labelledby="retire-title">
        <h2 id="retire-title" class="text-[15px] font-semibold text-[var(--text-primary)]">Retire</h2>
        <p class="text-[13px] text-[var(--text-secondary)]">
          A retired plan leaves the compare list, Checkout and the portal’s plan changes. Its subscribers keep it until
          they change plan or cancel. Retiring can’t be undone.
        </p>
        <button type="button" class="btn btn-danger self-start" onclick={() => (retiring = true)}>Retire plan…</button>
      </section>
    {/if}
  {/if}

  <section class="card p-4" aria-label="Details">
    <dl class="flex flex-col gap-1">
      <CopyValue label="Plan id" value={p.id} />
    </dl>
  </section>
{:else}
  <LoadingCard />
{/if}

{#if confirmingLimits && saved && plan.data}
  <ImpactDialog
    {planId}
    before={saved}
    after={confirmingLimits}
    caps={plan.data}
    onClose={() => (confirmingLimits = null)}
    onConfirm={() => {
      if (confirmingLimits) void save(confirmingLimits)
    }}
  />
{/if}

{#if pricing && plan.data}
  <PriceDialog
    {planId}
    planName={plan.data.plan.name}
    currencies={plan.data.currencies}
    entry={pricing.entry}
    onClose={() => (pricing = null)}
    onSaved={(answer) => {
      take(answer, false)
      notice = 'The price was saved.'
    }}
  />
{/if}

{#if deleting && plan.data}
  {@const entry = deleting}
  <ConfirmDialog
    title="Delete this price?"
    subtitle={plan.data.plan.name}
    confirmLabel="Delete price"
    busyLabel="Deleting…"
    doing="delete the price"
    danger
    change={() => recentSignIn.run(() => api.deletePrice(planId, entry.id))}
    onDone={(answer) => {
      take(answer, false)
      notice = 'The price was deleted.'
    }}
    onClose={() => {
      deleting = null
      dialogClosed()
    }}
  >
    <p class="text-[13px] text-[var(--text-secondary)]">
      The {entry.currency.toUpperCase()} price from {formatDay(entry.starts_at, navigator.language)} hasn’t taken
      effect, so no one pays it. Its Stripe price is archived, and the price before it stays in force.
    </p>
  </ConfirmDialog>
{/if}

{#if retiring && plan.data}
  {@const p = plan.data.plan}
  <ConfirmDialog
    title="Retire {p.name}?"
    confirmLabel="Retire plan"
    busyLabel="Retiring…"
    doing="retire the plan"
    danger
    change={() => recentSignIn.run(() => api.retirePlan(planId))}
    onDone={(answer) => {
      take(answer, false)
      notice = 'The plan was retired.'
    }}
    onClose={() => {
      retiring = false
      dialogClosed()
    }}
  >
    <p class="text-[13px] text-[var(--text-secondary)]">
      No one can buy it any more: it leaves the compare list, Checkout and the portal, and its Stripe prices are
      archived. Its {pluralize(p.subscribers, 'subscriber')} keep it until they change plan or cancel.
    </p>
    <p class="text-[13px] text-[var(--text-secondary)]">Retiring can’t be undone.</p>
  </ConfirmDialog>
{/if}
