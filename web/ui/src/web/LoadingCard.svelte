<script lang="ts">
  import Skeleton from '../components/Skeleton.svelte'

  // A page's place while its first load is out: a card of three text-line
  // skeletons, announced as loading.
</script>

<div class="card p-4 flex flex-col gap-3" role="status" aria-label="Loading">
  <Skeleton class="h-4 w-1/3" />
  <Skeleton class="h-4 w-2/3" />
  <Skeleton class="h-4 w-1/2" />
</div>
