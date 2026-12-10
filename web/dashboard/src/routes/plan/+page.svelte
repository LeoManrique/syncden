<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { goto } from '$app/navigation'
  import { resolve } from '$app/paths'
  import { page } from '$app/state'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import Skeleton from '@syncden/ui/components/Skeleton.svelte'
  import { planTitle } from '@syncden/ui/utils/format'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import CurrentPlanCard from '#lib/components/plan/CurrentPlanCard.svelte'
  import PlanOptions from '#lib/components/plan/PlanOptions.svelte'
  import { api, ApiError, type PortalFlow } from '#lib/api.ts'
  import { currencyChoices, isSubscribed, returnOf, type Return } from '#lib/billing.ts'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import { localCurrency, pickCurrency } from '@syncden/ui/web/plans.ts'

  // The plan and its billing actions, and the plans on offer in the picked
  // currency. After a return from Stripe the page reloads the plan for a
  // while, until the webhook's change shows.

  const billing = new Loader(async () => {
    const [me, plans] = await Promise.all([api.billingMe(), api.plans()])
    return { me, plans }
  })

  // The currency the prices show in, kept in the browser for the next visit.
  const CURRENCY_KEY = 'syncden.dashboard.currency'
  let currency = $state('')

  // What the person came back from, the line that says how it went, the
  // action whose Stripe page is opening (by its label), and why one failed,
  // shown in the section of the button that failed.
  type Section = 'plan' | 'offers'
  let returned: Return = null
  let notice = $state('')
  let opening = $state<string | null>(null)
  let actionError = $state<{ section: Section; message: string } | null>(null)

  // How often, and how long, the page reloads the plan after Stripe.
  const SETTLE_EVERY_MS = 2000
  const SETTLE_TRIES = { checkout: 10, portal: 5 }

  onMount(() => {
    returned = returnOf(page.url.searchParams)
    notice = noticeFor(returned)
    // The query has done its work: dropping it keeps a reload or a sign-in
    // that returns here from saying it again. The same route, so the page
    // stays as it is.
    if (returned !== null) void goto(resolve('/plan'), { replace: true, reset: false })

    let stopped = false
    void (async () => {
      await billing.load()
      if (returned === 'checkout_success') await settle(SETTLE_TRIES.checkout, () => stopped)
      if (returned === 'portal') await settle(SETTLE_TRIES.portal, () => stopped)
    })()
    return () => {
      stopped = true
    }
  })

  function noticeFor(from: Return): string {
    switch (from) {
      case 'checkout_success':
        return 'Thanks! Your new plan is being set up…'
      case 'checkout_cancel':
        return 'Checkout was canceled. Nothing was charged.'
      case 'portal':
        return 'Changes you made show here in a moment.'
      case null:
        return ''
    }
  }

  // Reloads the plan until a Checkout has landed (or, after the portal, for
  // a few tries, since nothing says what changed there), then says how it
  // ended.
  async function settle(tries: number, stopped: () => boolean) {
    for (let i = 0; i < tries; i++) {
      if (returned === 'checkout_success' && billing.data && isSubscribed(billing.data.me)) break
      await new Promise((done) => setTimeout(done, SETTLE_EVERY_MS))
      if (stopped()) return
      await billing.refresh()
    }
    if (returned === 'portal') {
      notice = ''
    } else if (returned === 'checkout_success') {
      notice =
        billing.data && isSubscribed(billing.data.me)
          ? `Your ${planTitle(billing.data.me.plan_name, billing.data.me.plan_id)} plan is ready.`
          : 'Your payment went through. Your new plan shows here within a few minutes.'
    }
  }

  // The prices' currency settles once the plans are known: the one picked
  // before, else the reader's own, else the first on offer (a subscriber's
  // is the one their subscription bills in).
  $effect(() => {
    if (!billing.data || currency !== '') return
    const choices = currencyChoices(billing.data.me, billing.data.plans)
    currency = pickCurrency(readPicked(), localCurrency(navigator.language), choices) ?? ''
  })

  $effect(() => {
    if (currency === '') return
    try {
      localStorage.setItem(CURRENCY_KEY, currency)
    } catch {
      // Storage blocked: the pick lasts this visit.
    }
  })

  function readPicked(): string | null {
    try {
      return localStorage.getItem(CURRENCY_KEY)
    } catch {
      return null
    }
  }

  // Opens a Stripe page: the relay makes the session, the browser leaves
  // for it. A failure stays on the page, in the section of the button, and
  // focus goes back to that button (disabled while it was opening, it lost
  // focus).
  async function openStripe(label: string, section: Section, session: () => Promise<string>) {
    const button = document.activeElement instanceof HTMLElement ? document.activeElement : null
    opening = label
    actionError = null
    try {
      location.assign(await session())
    } catch (err) {
      opening = null
      actionError = { section, message: failureOf(err) }
      if (err instanceof ApiError && err.status === 409) void billing.refresh()
      await tick()
      button?.focus()
    }
  }

  function failureOf(err: unknown): string {
    if (!(err instanceof ApiError)) return 'Stripe couldn’t be opened. Try again in a moment.'
    if (err.status === 0) return 'Can’t reach Syncden. Check your connection, then try again.'
    if (err.status === 503) return 'Billing isn’t available right now. Try again later.'
    if (err.status === 409) return 'Your plan changed in the meantime, so the page shows it again. Try once more.'
    if (err.status === 422) return 'Stripe can’t make that change to your subscription as it stands.'
    return 'Stripe couldn’t be opened. Try again in a moment.'
  }

  function errorIn(section: Section): string {
    return actionError?.section === section ? actionError.message : ''
  }
</script>

<!-- Back from Stripe through the browser's history, the page may come back
     as it was left: no action is opening any more, and the plan may have
     changed there. -->
<svelte:window
  onpageshow={(e) => {
    if (!e.persisted) return
    opening = null
    void billing.refresh()
  }}
/>

<PageColumn>
  <PageHeader title="Plan & billing" description="Your plan, what you use of it, and the plans you can switch to." />

  <!-- Always in the page, so a screen reader hears the line when it appears;
       out of sight while empty. -->
  <p class="text-[13px] text-[var(--text-secondary)] {notice === '' ? 'sr-only' : ''}" role="status">{notice}</p>

  {#if billing.failure}
    <LoadFailed failure={billing.failure} what="Your plan" onRetry={() => void billing.load()} />
  {:else if billing.data}
    {@const data = billing.data}
    <CurrentPlanCard
      me={data.me}
      {opening}
      error={errorIn('plan')}
      onPortal={(flow: PortalFlow, label: string) => void openStripe(label, 'plan', () => api.portal(flow))}
    />
    {#if data.plans.length > 0}
      <PlanOptions
        plans={data.plans}
        me={data.me}
        currencies={currencyChoices(data.me, data.plans)}
        bind:currency
        {opening}
        error={errorIn('offers')}
        onChoose={(plan, action) =>
          void openStripe(action.label, 'offers', () =>
            action.kind === 'checkout' ? api.checkout(plan.id, currency) : api.portal(action.flow),
          )}
      />
    {/if}
  {:else}
    <div class="card p-5 flex flex-col gap-3" role="status" aria-label="Loading">
      <Skeleton class="h-4 w-1/4" />
      <Skeleton class="h-6 w-1/3" />
      <Skeleton class="h-1.5 w-full" />
    </div>
  {/if}
</PageColumn>
