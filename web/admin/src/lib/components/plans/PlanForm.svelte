<script lang="ts">
  import { formatSize } from '@syncden/ui/utils/format'
  import Toggle from '@syncden/ui/components/Toggle.svelte'
  import Field from '../Field.svelte'
  import SizeField from './SizeField.svelte'
  import type { PlanCatalog } from '../../api.ts'
  import { enforcedFileSize, enforcedStorage, planSummary, readDraft, type PlanDraft } from '../../plans.ts'

  // A plan's name and limits, in units, with the summary line read back as
  // they are typed. A limit the relay's cap lowers says what is in force.
  // Each field shows what is wrong with it: a number that does not parse,
  // or the relay's refusal (`errors`, by the relay's field names).
  interface Props {
    draft: PlanDraft
    errors: Record<string, string>
    catalog: PlanCatalog
    disabled?: boolean
  }

  let { draft = $bindable(), errors, catalog, disabled = false }: Props = $props()

  let read = $derived(readDraft(draft))
  // A field's error: what was typed first, then the relay's.
  let errorOf = $derived((field: string) => read.errors[field] ?? errors[field])
  let summary = $derived(Object.keys(read.errors).length === 0 ? planSummary(read.fields) : '')
  let storageInForce = $derived(enforcedStorage(read.fields.storage_bytes, catalog))
  let fileSizeInForce = $derived(enforcedFileSize(read.fields.max_file_size, catalog))
</script>

<div class="grid grid-cols-2 phone:grid-cols-1 gap-4">
  <Field label="Name" error={errorOf('name')}>
    {#snippet children({ id, describedBy, invalid })}
      <input {id} class="input" type="text" maxlength="64" autocomplete="off" aria-describedby={describedBy} aria-invalid={invalid} {disabled} bind:value={draft.name} />
    {/snippet}
  </Field>
  <Field label="Description" hint="Shown under the name where people compare plans." error={errorOf('description')}>
    {#snippet children({ id, describedBy, invalid })}
      <input {id} class="input" type="text" maxlength="300" autocomplete="off" aria-describedby={describedBy} aria-invalid={invalid} {disabled} bind:value={draft.description} />
    {/snippet}
  </Field>

  <Field
    label="Storage"
    hint={storageInForce < read.fields.storage_bytes ? `The relay’s storage cap holds it to ${formatSize(storageInForce)}.` : undefined}
    error={errorOf('storage_bytes')}
  >
    {#snippet children({ id, describedBy, invalid })}
      <SizeField {id} label="Storage" {describedBy} {invalid} {disabled} bind:value={draft.storage} />
    {/snippet}
  </Field>
  <Field label="Devices" error={errorOf('max_devices')}>
    {#snippet children({ id, describedBy, invalid })}
      <input {id} class="input tabular-nums" type="text" inputmode="numeric" autocomplete="off" aria-describedby={describedBy} aria-invalid={invalid} {disabled} bind:value={draft.maxDevices} />
    {/snippet}
  </Field>

  <Field
    label="Largest file"
    hint={fileSizeInForce > 0 && fileSizeInForce !== read.fields.max_file_size
      ? `The relay’s file size cap holds it to ${formatSize(fileSizeInForce)}.`
      : undefined}
    error={errorOf('max_file_size')}
  >
    {#snippet children({ id, describedBy, invalid })}
      <div class="flex items-center gap-3 min-w-0">
        <!-- With no limit there is no size to enter, so the label names the switch. -->
        <Toggle
          id={draft.fileSizeLimited ? undefined : id}
          active={draft.fileSizeLimited}
          title="Limit the file size"
          {disabled}
          onToggle={() => (draft.fileSizeLimited = !draft.fileSizeLimited)}
        />
        {#if draft.fileSizeLimited}
          <div class="flex-1 min-w-0">
            <SizeField {id} label="Largest file" {describedBy} {invalid} {disabled} bind:value={draft.fileSize} />
          </div>
        {:else}
          <span class="text-[13px] text-[var(--text-secondary)]">No limit</span>
        {/if}
      </div>
    {/snippet}
  </Field>
  <Field label="Versions kept of each file" error={errorOf('max_versions')}>
    {#snippet children({ id, describedBy, invalid })}
      <input {id} class="input tabular-nums" type="text" inputmode="numeric" autocomplete="off" aria-describedby={describedBy} aria-invalid={invalid} {disabled} bind:value={draft.maxVersions} />
    {/snippet}
  </Field>

  <Field label="Trial (days)" hint="0 for no trial." error={errorOf('trial_days')}>
    {#snippet children({ id, describedBy, invalid })}
      <input {id} class="input tabular-nums" type="text" inputmode="numeric" autocomplete="off" aria-describedby={describedBy} aria-invalid={invalid} {disabled} bind:value={draft.trialDays} />
    {/snippet}
  </Field>
  <div class="flex flex-col gap-1 min-w-0">
    <span class="text-[12px] text-[var(--text-muted)]">For sale</span>
    <div class="flex items-center gap-3 min-h-[34px]">
      <Toggle active={draft.listed} title="Listed where people compare plans" {disabled} onToggle={() => (draft.listed = !draft.listed)} />
      <span class="text-[13px] text-[var(--text-secondary)]">{draft.listed ? 'Listed where people compare plans' : 'Hidden; an override can still give it'}</span>
    </div>
  </div>
</div>

<p class="text-[13px] text-[var(--text-secondary)]" aria-live="polite">
  {#if summary}
    <span class="text-[var(--text-muted)]">Reads as:</span> {summary}
  {:else}
    <span class="text-[var(--text-muted)]">Fix the fields above to see the summary.</span>
  {/if}
</p>
