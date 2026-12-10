<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { resolve } from '$app/paths'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import PageColumn from '@syncden/ui/components/PageColumn.svelte'
  import LoadFailed from '@syncden/ui/web/LoadFailed.svelte'
  import LoadingCard from '@syncden/ui/web/LoadingCard.svelte'
  import PageHeader from '@syncden/ui/web/PageHeader.svelte'
  import { Loader } from '@syncden/ui/web/loader.svelte.ts'
  import PlanRow from '#lib/components/plans/PlanRow.svelte'
  import { api } from '#lib/api.ts'
  import { sessionEnded } from '#lib/session.svelte.ts'
  import { refusalOf } from '#lib/write-errors.ts'

  // Every plan, in the order the compare list shows them: its limits, its
  // prices, whether it is for sale and how many accounts are on it. Up and
  // down move a plan in that order; a plan's page edits it.

  const plans = new Loader(api.plans, sessionEnded)

  let moving = $state(false)
  let moveError = $state<string | null>(null)
  let notice = $state('')

  onMount(() => {
    void plans.load()
  })

  // Swaps the plan at `index` with its neighbour, then keeps focus on the
  // button that moved it, or on its other one once it reaches an end.
  async function move(index: number, step: -1 | 1) {
    const data = plans.data
    if (!data) return
    const list = data.plans
    const ids = list.map((p) => p.id)
    const target = index + step
    ;[ids[index], ids[target]] = [ids[target], ids[index]]
    const moved = list[index]
    moving = true
    moveError = null
    notice = ''
    try {
      // The relay answers the order it saved; the list takes it as it is.
      const { ids: order } = await api.reorderPlans(ids)
      const byId = new Map(list.map((p) => [p.id, p]))
      plans.set({ ...data, plans: order.flatMap((id) => byId.get(id) ?? []) })
      notice = `${moved.name} moved ${step < 0 ? 'up' : 'down'}.`
    } catch (err) {
      moveError = refusalOf(err, 'move the plan')
    } finally {
      moving = false
    }
    await tick()
    const [same, other] = step < 0 ? ['up', 'down'] : ['down', 'up']
    const button = document.getElementById(`move-${same}-${moved.id}`) as HTMLButtonElement | null
    ;(button && !button.disabled ? button : document.getElementById(`move-${other}-${moved.id}`))?.focus()
  }
</script>

<PageColumn>
  <div class="flex items-start justify-between gap-3">
    <PageHeader title="Plans" description="The plans in the order people compare them, with their limits and prices." />
    <a href={resolve('/plans/new')} class="btn btn-primary shrink-0">
      <Icon name="plus" class="w-3.5 h-3.5" />
      New plan
    </a>
  </div>

  <p class="sr-only" role="status">{notice}</p>

  {#if plans.failure}
    <LoadFailed failure={plans.failure} what="The plans" onRetry={() => void plans.load()} />
  {:else if plans.data}
    {@const data = plans.data}
    <section class="card overflow-hidden" aria-label="Plans">
      <ol class="divide-y divide-[var(--surface-border)]">
        {#each data.plans as plan, i (plan.id)}
          <PlanRow
            {plan}
            currencies={data.currencies}
            canMoveUp={i > 0}
            canMoveDown={i < data.plans.length - 1}
            {moving}
            onMove={(step) => void move(i, step)}
          />
        {/each}
      </ol>
    </section>
    {#if moveError}
      <InlineError message={moveError} />
    {/if}
  {:else}
    <LoadingCard />
  {/if}
</PageColumn>
