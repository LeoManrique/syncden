<script lang="ts">
  // A thin bar with a segment sliding across: progress without a percentage,
  // since the sync service reports files left, not bytes moved.
</script>

<div class="relative h-[3px] w-full overflow-hidden rounded-full bg-[var(--surface-hover)]">
  <div class="segment absolute inset-y-0 w-[35%] rounded-full bg-[var(--accent-primary)]"></div>
</div>

<style>
  .segment {
    animation: slide 1.4s ease-in-out infinite;
  }

  @keyframes slide {
    from {
      left: -35%;
    }
    to {
      left: 100%;
    }
  }
</style>
