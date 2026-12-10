<script lang="ts">
  interface Props {
    class?: string
  }
  let { class: klass = 'h-4 w-full' }: Props = $props()
</script>

<div class="skeleton {klass}"></div>
