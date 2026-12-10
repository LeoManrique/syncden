<script lang="ts">
  import ChangeInspector from './ChangeInspector.svelte'
  import InspectorCard from './InspectorCard.svelte'
  import InspectorSplit from './InspectorSplit.svelte'
  import type { FileEventInfo } from '@syncden/ui/contract/types'

  // A list of changes with the picked one's details beside it. `events` are the
  // changes the list shows; a pick outside them shows no details. It is
  // `height` px tall, or fills its flex column without one.
  interface Props {
    events: FileEventInfo[]
    selection: string | null
    showsFolder: boolean
    height?: number
    list: import('svelte').Snippet
  }

  let { events, selection = $bindable(), showsFolder, height, list }: Props = $props()

  let picked = $derived(events.find((e) => e.event_id === selection))
</script>

{#snippet inspector()}
  {#if picked}
    <InspectorCard onClose={() => (selection = null)}>
      {#key picked.event_id}
        <ChangeInspector event={picked} {showsFolder} />
      {/key}
    </InspectorCard>
  {/if}
{/snippet}

<InspectorSplit showsInspector={picked !== undefined} {height} {list} {inspector} />
