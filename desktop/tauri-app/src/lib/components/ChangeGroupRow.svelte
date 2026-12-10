<script lang="ts">
  import { slide } from 'svelte/transition'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import MiddleText from '@syncden/ui/components/MiddleText.svelte'
  import StatusLead from './StatusLead.svelte'
  import StatusPill from '@syncden/ui/components/StatusPill.svelte'
  import { activityEventStyles } from '../config/statusConfig'
  import { configStore } from '../stores/config.svelte'
  import { devicesStore } from '../stores/devices.svelte'
  import { tickStore } from '@syncden/ui/stores/tick.svelte.ts'
  import {
    groupDirectory,
    groupExtra,
    groupObject,
    isSingle,
    newest,
    pathText,
    type ChangeGroup,
    type ChangeListPlace,
  } from '../utils/changeGrouping'
  import { formatTimeAgo } from '@syncden/ui/utils/format'
  import { folderLocation } from './inspector'
  import type { FileEventInfo } from '@syncden/ui/contract/types'

  // One group of changes ("Modified 2 files"), with where, which other device
  // made it, and when. A lone change picks itself; a group unfolds into its
  // changes, each pickable the same way.
  interface Props {
    group: ChangeGroup
    place: ChangeListPlace
    selection: string | null
  }

  let { group, place, selection = $bindable() }: Props = $props()

  let expanded = $state(false)
  let single = $derived(isSingle(group))
  let latest = $derived(newest(group))
  let style = $derived(activityEventStyles[latest.event_type])
  let time = $derived(formatTimeAgo(latest.created_at, tickStore.now))
  let device = $derived(group.origin === null ? null : devicesStore.deviceLabel(group.origin))

  // "tesis › chapters" on Activity, "chapters" on the folder's own page,
  // then the names of a group the sentence only counts.
  let location = $derived.by(() => {
    const parts: string[] = []
    const directory = groupDirectory(group)
    if (place.kind === 'activity' && place.showsFolder) {
      parts.push(folderLocation(configStore.nameOf(latest.sync_folder), directory))
    } else if (directory) {
      parts.push(directory)
    }
    const extra = groupExtra(group)
    if (extra) parts.push(extra)
    return parts.join(' · ')
  })
</script>

<div>
  {#if single}
    <button
      type="button"
      class="row-button"
      class:selected={selection === latest.event_id}
      title={pathText(latest)}
      onclick={() => (selection = latest.event_id)}
    >
      {@render summary()}
    </button>
  {:else}
    <button type="button" class="row-button" aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
      {@render summary()}
    </button>
  {/if}
  {#if expanded}
    <div class="pb-2" transition:slide={{ duration: 200 }}>
      {#each group.events as event (event.event_id)}
        <button
          type="button"
          class="row-button"
          class:selected={selection === event.event_id}
          onclick={() => (selection = event.event_id)}
        >
          {@render detailLine(event)}
        </button>
      {/each}
    </div>
  {/if}
</div>

{#snippet summary()}
  <div class="flex items-center gap-3 px-4 py-[9px] text-left">
    <StatusLead {style} />
    <div class="flex-1 min-w-0 flex flex-col gap-0.5">
      <span class="text-[13px] font-medium truncate">
        <span class="text-[var(--text-secondary)]">{style.label}</span>
        <span class="text-[var(--text-primary)]">{groupObject(group)}</span>
      </span>
      {#if location}
        <span class="text-[11px] text-[var(--text-muted)] truncate">{location}</span>
      {/if}
    </div>
    <!-- Changes made here carry no mark: they are most of the list. -->
    {#if device}
      <span class="shrink-0" title={device.full}>
        <StatusPill label={device.short} color="var(--accent-primary)" bgColor="var(--accent-subtle)" />
      </span>
    {/if}
    <span class="shrink-0 min-w-12 text-right text-[11px] tabular-nums text-[var(--text-muted)]" title={time.tooltip}>
      {time.label}
    </span>
    <span
      class="shrink-0 w-2.5 flex justify-center text-[var(--text-faint)] transition-transform duration-200"
      class:rotate-90={expanded}
      class:invisible={single}
    >
      <Icon name="chevron-right" class="w-[9px] h-[9px]" />
    </span>
  </div>
{/snippet}

<!-- One change of an unfolded group, with its own time: a file rewritten
     several times has a line per write. The right padding puts the time
     under the group's own. -->
{#snippet detailLine(event: FileEventInfo)}
  {@const eventStyle = activityEventStyles[event.event_type]}
  {@const text = pathText(event)}
  {@const eventTime = formatTimeAgo(event.created_at, tickStore.now)}
  <div class="flex items-center gap-2 pl-[54px] pr-[38px] py-1 text-left">
    <span class="w-3 shrink-0 flex justify-center" style:color={eventStyle.color}>
      <Icon name={event.is_directory ? 'folder' : eventStyle.icon} class="w-2.5 h-2.5" />
    </span>
    <MiddleText {text} tail={24} class="flex-1 text-xs text-[var(--text-secondary)]" />
    <span class="shrink-0 text-[11px] tabular-nums text-[var(--text-muted)]" title={eventTime.tooltip}>{eventTime.label}</span>
  </div>
{/snippet}

<style>
  .row-button {
    display: block;
    width: 100%;
    cursor: default;
    outline: none;
  }
  .row-button:hover,
  .row-button:focus-visible {
    background-color: var(--surface-hover);
  }
  /* After the hover rule, so a picked row keeps its colour under the
     pointer. */
  .row-button.selected {
    background-color: var(--accent-subtle);
  }
</style>
