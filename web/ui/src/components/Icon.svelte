<script lang="ts">
  import { icons, type IconName } from './icons'

  interface Props {
    name: IconName
    class?: string
    size?: number | string
    title?: string
  }

  let { name, class: klass = 'w-4 h-4', size, title }: Props = $props()

  let def = $derived(icons[name])
  let mode = $derived(def.mode ?? 'stroke')
  let strokeWidth = $derived(def.strokeWidth ?? 2)
</script>

<svg
  class={klass}
  viewBox="0 0 24 24"
  fill={mode === 'fill' ? 'currentColor' : 'none'}
  stroke={mode === 'stroke' ? 'currentColor' : 'none'}
  stroke-width={mode === 'stroke' ? strokeWidth : undefined}
  stroke-linecap="round"
  stroke-linejoin="round"
  width={size}
  height={size}
  aria-hidden={title ? undefined : true}
  role={title ? 'img' : undefined}
>
  {#if title}<title>{title}</title>{/if}
  {@html def.body}
</svg>
