<script lang="ts">
  import type { Snippet } from 'svelte'
  import BrandMark from '../components/BrandMark.svelte'
  import Icon from '../components/Icon.svelte'
  import type { FramePlace } from './frame'

  // A web app's frame: on a wide screen a sidebar with the brand, the places
  // and the signed-in person at its foot; on a narrower one a bar with the
  // brand and a menu that opens the same list. The page beside or under it
  // scrolls on its own on a wide screen, and with the document on a phone,
  // so the browser's bars can tuck away.
  interface Props {
    /** Where the brand links to: the app's first page. */
    brandHref: string
    /** A word beside the brand that tells this app apart ("Operator"). */
    badge?: string
    places: FramePlace[]
    /** The current page's path; any change closes the phone's menu. */
    path: string
    /** The foot of the sidebar and of the menu: the signed-in person. */
    foot: Snippet
    children: Snippet
  }

  let { brandHref, badge, places, path, foot, children }: Props = $props()

  let menuOpen = $state(false)
  let menuButton = $state<HTMLButtonElement>()

  // A navigation, the browser's Back included, closes the menu.
  $effect(() => {
    void path
    menuOpen = false
  })

  // Any link in the menu closes it, a link of the foot or to the page
  // already shown included, which navigates nowhere and so changes no path.
  function closeOnLinkClick(menu: HTMLElement) {
    function close(event: MouseEvent) {
      if (event.target instanceof Element && event.target.closest('a')) menuOpen = false
    }
    menu.addEventListener('click', close)
    return () => menu.removeEventListener('click', close)
  }

  // Escape closes it and puts focus back on its button, since a focused link
  // inside it goes away with it.
  function closeOnEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !menuOpen) return
    menuOpen = false
    menuButton?.focus()
  }
</script>

<svelte:window onkeydown={closeOnEscape} />

{#snippet brand()}
  <a href={brandHref} class="min-w-0 flex items-center gap-2.5 rounded-[8px]">
    <BrandMark size={28} />
    <span class="text-[15px] font-semibold tracking-tight text-[var(--text-primary)]">Syncden</span>
    {#if badge}
      <span class="badge badge-neutral">{badge}</span>
    {/if}
  </a>
{/snippet}

{#snippet place(item: FramePlace)}
  <li>
    <a
      href={item.href}
      aria-current={item.current ? 'page' : undefined}
      class="flex items-center gap-2.5 px-2.5 py-2 md:py-1.5 rounded-[8px] text-sm transition-colors duration-150
        {item.current
          ? 'bg-[var(--accent-subtle)] text-[var(--accent-primary)] font-medium'
          : 'text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'}"
    >
      <Icon name={item.icon} class="w-4 h-4 shrink-0" />
      <span class="truncate">{item.title}</span>
    </a>
  </li>
{/snippet}

<div class="min-h-dvh md:h-dvh md:flex bg-[var(--bg-primary)]">
  <aside class="hidden md:flex w-[224px] shrink-0 flex-col bg-[var(--bg-secondary)] border-r border-[var(--surface-border)]">
    <div class="shrink-0 p-3">{@render brand()}</div>
    <nav aria-label="Sections" class="flex-1 overflow-y-auto p-2 border-t border-[var(--surface-border)]">
      <ul class="flex flex-col gap-0.5">
        {#each places as item (item.href)}
          {@render place(item)}
        {/each}
      </ul>
    </nav>
    <div class="shrink-0 p-1.5 border-t border-[var(--surface-border)]">{@render foot()}</div>
  </aside>

  <header class="md:hidden sticky top-0 z-10 bg-[var(--bg-secondary)] border-b border-[var(--surface-border)]">
    <div class="h-14 px-4 flex items-center justify-between gap-3">
      {@render brand()}
      <button
        bind:this={menuButton}
        type="button"
        class="w-10 h-10 -mr-2 flex items-center justify-center rounded-[8px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] transition-colors"
        aria-label="Menu"
        aria-expanded={menuOpen}
        aria-controls="frame-menu"
        onclick={() => (menuOpen = !menuOpen)}
      >
        <Icon name={menuOpen ? 'x' : 'menu'} class="w-5 h-5" />
      </button>
    </div>
    {#if menuOpen}
      <nav id="frame-menu" aria-label="Sections" {@attach closeOnLinkClick} class="px-2 pb-2 flex flex-col gap-1">
        <ul class="flex flex-col gap-0.5">
          {#each places as item (item.href)}
            {@render place(item)}
          {/each}
        </ul>
        <div class="pt-1 border-t border-[var(--surface-border)]">{@render foot()}</div>
      </nav>
    {/if}
  </header>

  <div class="flex-1 min-w-0 flex flex-col md:overflow-hidden">
    {@render children()}
  </div>
</div>
