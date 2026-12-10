<script lang="ts">
  import Icon from './Icon.svelte'
  import type { IconName } from './icons'

  interface Props {
    icon?: IconName
    iconClass?: string
    title: string
    description?: string
    children?: import('svelte').Snippet
  }

  let { icon, iconClass = 'empty-state-icon', title, description, children }: Props = $props()
</script>

<div class="empty-state">
  {#if icon}
    <Icon name={icon} class={iconClass} />
  {/if}
  <p class="empty-state-title">{title}</p>
  {#if description}
    <p class="empty-state-description">{description}</p>
  {/if}
  {#if children}
    {@render children()}
  {/if}
</div>
