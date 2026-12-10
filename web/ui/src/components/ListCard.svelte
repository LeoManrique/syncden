<script lang="ts">
  import SectionHeader from './SectionHeader.svelte'
  import type { IconName } from './icons'

  // A card with a `SectionHeader` on top, its controls in `trailing`, and
  // rows separated by rules under it. Rows bring their own padding.
  interface Props {
    icon?: IconName
    title: string
    subtitle?: string
    trailing?: import('svelte').Snippet
    children: import('svelte').Snippet
  }

  let { icon, title, subtitle, trailing, children }: Props = $props()
</script>

<section class="card overflow-hidden">
  <div class="px-4 pt-3.5 pb-2.5 border-b border-[var(--surface-border)]">
    <SectionHeader {icon} {title} {subtitle} flush children={trailing} />
  </div>
  <div class="divide-y divide-[var(--surface-border)]">
    {@render children()}
  </div>
</section>
