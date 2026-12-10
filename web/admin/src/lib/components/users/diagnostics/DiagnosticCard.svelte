<script lang="ts">
  import type { Snippet } from 'svelte'
  import SectionHeader from '@syncden/ui/components/SectionHeader.svelte'
  import type { IconName } from '@syncden/ui/components/icons'

  // One of a user page's diagnostics, closed until the operator opens it:
  // each page it reads shows the account's file names and is recorded in
  // the audit log, so nothing is read just by opening the user page.
  // `onOpen` loads the first page; `controls` take their own row under the
  // header once open, so a phone keeps the title whole.
  interface Props {
    icon: IconName
    title: string
    description: string
    onOpen: () => void
    controls?: Snippet
    children: Snippet
  }

  let { icon, title, description, onOpen, controls, children }: Props = $props()

  let open = $state(false)

  function show() {
    open = true
    onOpen()
  }
</script>

<section class="card overflow-hidden">
  <div class="px-4 pt-3.5 pb-2.5 border-b border-[var(--surface-border)] flex flex-col gap-2">
    <SectionHeader {icon} {title} subtitle={description} flush>
      {#if !open}
        <button type="button" class="btn btn-secondary" onclick={show}>Show</button>
      {/if}
    </SectionHeader>
    {#if open && controls}
      <div class="flex flex-wrap items-center gap-2">
        {@render controls()}
      </div>
    {/if}
  </div>
  {#if open}
    {@render children()}
  {/if}
</section>
