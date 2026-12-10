<script lang="ts">
  import ChangeGroupRow from './ChangeGroupRow.svelte'
  import type { ChangeGroup, ChangeListPlace } from '../utils/changeGrouping'

  // The groups of one day (or a Changes tab's latest) as a card of rows.
  // `selection` is the `event_id` of the change whose details show beside
  // the list.
  interface Props {
    groups: ChangeGroup[]
    place: ChangeListPlace
    selection: string | null
  }

  let { groups, place, selection = $bindable() }: Props = $props()
</script>

<div class="card overflow-hidden divide-y divide-[var(--surface-border)]">
  {#each groups as group (group.id)}
    <ChangeGroupRow {group} {place} bind:selection />
  {/each}
</div>
