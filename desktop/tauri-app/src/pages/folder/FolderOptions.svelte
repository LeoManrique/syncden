<script lang="ts">
  import { onDestroy } from 'svelte'
  import DeviceRow from '../../lib/components/DeviceRow.svelte'
  import FormField from '@syncden/ui/components/FormField.svelte'
  import Icon from '@syncden/ui/components/Icon.svelte'
  import InlineError from '@syncden/ui/components/InlineError.svelte'
  import ListCard from '@syncden/ui/components/ListCard.svelte'
  import PatternEditor from '../../lib/components/PatternEditor.svelte'
  import ReadOnlyField from '@syncden/ui/components/ReadOnlyField.svelte'
  import SectionHeader from '@syncden/ui/components/SectionHeader.svelte'
  import { ContractCopy } from '@syncden/ui/contract/copy'
  import { ContractLayout } from '@syncden/ui/contract/layout'
  import { configStore, mutationTarget } from '../../lib/stores/config.svelte'
  import { devicesStore } from '../../lib/stores/devices.svelte'
  import { navStore } from '../../lib/stores/nav.svelte'
  import { fillCopy } from '@syncden/ui/utils/format'
  import { FolderMode, type FolderInfo } from '@syncden/ui/contract/types'

  // A folder page's Options tab: the folder's name with its fixed ID and
  // location, the devices that sync it, its rules, and removing it from this
  // device. Two columns when wide enough; each card shows its own failure.
  let { folder }: { folder: FolderInfo } = $props()

  const gap = 16

  // The typed name; null while it is the folder's. It stays until a save
  // lands, so a refused name is there to fix; leaving the tab drops it and
  // its message together.
  let nameDraft = $state<string | null>(null)
  let name = $derived(nameDraft ?? folder.description)
  let nameTarget = $derived(mutationTarget.folderName(folder.id))
  let nameBusy = $derived(configStore.isBusy(nameTarget))
  let nameError = $derived(configStore.mutationErrors[nameTarget] ?? null)
  onDestroy(() => configStore.dismissMutationError(mutationTarget.folderName(folder.id)))

  // Enter bypasses the disabled button, so its guards are repeated.
  async function saveName() {
    const value = name
    if (value === folder.description || configStore.isBusy(nameTarget)) return
    if ((await configStore.updateFolder(folder.id, value)) && nameDraft === value) nameDraft = null
  }

  let thisDevice = $derived(devicesStore.thisDevice)
  let others = $derived(devicesStore.others(folder.id))
  let devicesSubtitle = $derived.by((): string | undefined => {
    if (!thisDevice) return undefined
    if (others.length === 0) return ContractCopy.folderPageDevicesOnlyThis
    return fillCopy(ContractCopy.folderPageDevicesCount, { count: others.length + 1 })
  })

  let patternsTarget = $derived(mutationTarget.folderPatterns(folder.id))
  let patternsError = $derived(configStore.mutationErrors[patternsTarget] ?? null)
  // Leaving the tab drops the editor's draft, so its message goes too.
  onDestroy(() => configStore.dismissMutationError(mutationTarget.folderPatterns(folder.id)))
  let globalPatterns = $derived.by(() => {
    const count = configStore.config?.global_ignore.length ?? 0
    if (count === 0) return ContractCopy.folderPageGlobalPatternsNone
    if (count === 1) return ContractCopy.folderPageGlobalPatternsOne
    return fillCopy(ContractCopy.folderPageGlobalPatterns, { count })
  })

  // The confirm stays up while its request is out and while a refusal's
  // message shows, so Cancel is always there to take the message with it.
  // Once the folder is gone its page closes.
  let confirmingRemove = $state(false)
  let removalTarget = $derived(mutationTarget.folderRemoval(folder.id))
  let removalBusy = $derived(configStore.isBusy(removalTarget))
  let removalError = $derived(configStore.mutationErrors[removalTarget] ?? null)
  // Until the list is read the note is conditional: the relay decides.
  let removeNote = $derived.by(() => {
    if (!devicesStore.known) return ContractCopy.folderPageRemoveNoteUnknown
    if (others.length === 0) return ContractCopy.folderPageRemoveNoteLast
    if (others.length === 1) return ContractCopy.folderPageRemoveNoteOne
    return fillCopy(ContractCopy.folderPageRemoveNoteMany, { count: others.length })
  })

  function cancelRemove() {
    confirmingRemove = false
    configStore.dismissMutationError(removalTarget)
  }
</script>

<!-- The editable name (the daemon's description: the page shows the ID
     while it is empty), and the ID and location, which can't change. -->
{#snippet nameCard()}
  <section class="card p-4 flex flex-col gap-2.5">
    <FormField label={ContractCopy.folderPageNameLabel}>
      <div class="flex gap-2">
        <input
          type="text"
          class="input flex-1 min-w-0"
          placeholder={folder.id}
          value={name}
          oninput={(e) => (nameDraft = e.currentTarget.value)}
          onkeydown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault()
              void saveName()
            }
          }}
        />
        <button type="button" class="btn btn-secondary" disabled={nameBusy || name === folder.description} onclick={() => void saveName()}>
          {ContractCopy.folderPageSave}
        </button>
      </div>
    </FormField>
    {#if nameError}
      <InlineError message={nameError} />
    {/if}
    <FormField label={ContractCopy.addFolderIdLabel}><ReadOnlyField value={folder.id} mono /></FormField>
    <FormField label={ContractCopy.folderPageLocationLabel}>
      <ReadOnlyField value={folder.path} />
    </FormField>
  </section>
{/snippet}

<!-- The devices that sync the folder, this one first, from the account's
     device list. Until the list is known it says so rather than guess. -->
{#snippet devicesCard()}
  <ListCard icon="device" title={ContractCopy.folderPageDevicesTitle} subtitle={devicesSubtitle}>
    {#if thisDevice}
      {#each [thisDevice, ...others] as device (device.device_id)}
        <DeviceRow {device} />
      {/each}
    {:else}
      <p class="px-4 py-3 text-xs text-[var(--text-faint)]">{ContractCopy.devicesUnknown}</p>
    {/if}
  </ListCard>
{/snippet}

<!-- The rules card's title, for the mode on screen, saved or not. -->
{#snippet rulesHeader(mode: FolderMode)}
  {@const only = mode === FolderMode.Only}
  <SectionHeader
    icon={only ? 'sync' : 'forbid'}
    title={only ? ContractCopy.folderPageOnlyTitle : ContractCopy.folderPageIgnoreTitle}
    subtitle={only ? ContractCopy.folderPageOnlySubtitle : ContractCopy.folderPageIgnoreSubtitle}
  />
{/snippet}

<!-- The folder's own rules, saved whole, and the way to the ignore list
     every folder shares. -->
{#snippet ignoreCard()}
  <section class="card p-4">
    <div class="flex flex-col gap-2.5">
      <PatternEditor
        patterns={folder.ignore}
        mode={folder.mode}
        include={folder.include}
        busy={configStore.isBusy(patternsTarget)}
        header={rulesHeader}
        onSave={(rules) => configStore.saveFolderRules(folder.id, rules)}
      />
      {#if patternsError}
        <InlineError message={patternsError} />
      {/if}
      <p class="text-[11px] text-[var(--text-muted)]">
        {globalPatterns}
        <button type="button" class="ml-1 font-medium text-[var(--accent-primary)] hover:underline" onclick={() => navStore.go('settings')}>
          {ContractCopy.folderPageEdit}
        </button>
      </p>
    </div>
  </section>
{/snippet}

<!-- Stops syncing the folder on this device, after a confirm. The files
     stay. -->
{#snippet removeCard()}
  <section class="card p-4 flex flex-col gap-2.5 items-start">
    <p class="text-[13px] font-medium text-[var(--text-primary)]">{ContractCopy.folderPageRemoveTitle}</p>
    <p class="text-xs text-[var(--text-muted)]">{removeNote}</p>
    {#if confirmingRemove || removalBusy || removalError}
      <div class="flex gap-2">
        <button type="button" class="btn btn-danger" disabled={removalBusy} onclick={() => void configStore.removeFolder(folder.id)}>
          {ContractCopy.folderPageConfirm}
        </button>
        <button type="button" class="btn btn-ghost" disabled={removalBusy} onclick={cancelRemove}>{ContractCopy.folderPageCancel}</button>
      </div>
    {:else}
      <button type="button" class="btn btn-danger" onclick={() => (confirmingRemove = true)}>
        <Icon name="trash" class="w-3 h-3" />{ContractCopy.folderPageRemove}
      </button>
    {/if}
    {#if removalError}
      <InlineError message={removalError} />
    {/if}
  </section>
{/snippet}

<div class="flex flex-wrap items-start" style:gap="{gap}px">
  <div class="flex-1 flex flex-col" style:gap="{gap}px" style:min-width="{ContractLayout.optionsColumnMinWidth}px">
    {@render nameCard()}
    {@render ignoreCard()}
  </div>
  <div class="flex-1 flex flex-col" style:gap="{gap}px" style:min-width="{ContractLayout.optionsColumnMinWidth}px">
    {@render devicesCard()}
    {@render removeCard()}
  </div>
</div>
