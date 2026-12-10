<script lang="ts">
  import Icon from './Icon.svelte'

  // The inline error for a control's failed request: an alert glyph and the
  // message, selectable so it can be pasted into a bug report. The owner sets
  // and clears the message and renders this only while one is set.
  interface Props {
    message: string
  }

  let { message }: Props = $props()
</script>

<div class="flex items-start gap-1.5 text-[var(--status-error)]" role="alert">
  <Icon name="alert" class="w-3 h-3 shrink-0 mt-0.5" />
  <p class="text-[11px] leading-snug break-words select-text">{message}</p>
</div>
