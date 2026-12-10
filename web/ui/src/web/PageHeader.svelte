<script lang="ts">
  import { siteName } from './site'

  // A page's title, in the browser tab beside the app's name and as the
  // page's one heading. The app moves focus to the heading after each
  // navigation, so a screen reader starts on the new page; `tabindex="-1"`
  // lets it take focus without joining the tab order.
  interface Props {
    title: string
    description?: string
  }

  let { title, description }: Props = $props()

  const site = siteName()
</script>

<svelte:head>
  <title>{title} · {site}</title>
</svelte:head>

<header class="flex flex-col gap-1">
  <h1 tabindex="-1" class="text-[22px] font-semibold tracking-tight text-[var(--text-primary)] [overflow-wrap:anywhere]">{title}</h1>
  {#if description}
    <p class="text-[13px] text-[var(--text-muted)]">{description}</p>
  {/if}
</header>
