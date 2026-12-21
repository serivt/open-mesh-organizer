<script lang="ts">
  // A padlock, shut while `locked` and open otherwise.
  let { locked, size = 18 }: { locked: boolean; size?: number } = $props();
</script>

<svg viewBox="0 0 24 24" width={size} height={size} aria-hidden="true">
  <rect x="5" y="11" width="14" height="10" rx="2" />
  {#if locked}
    <path d="M8 11V8a4 4 0 018 0v3" />
  {:else}
    <path d="M8 11V8a4 4 0 017.6-1.7" />
  {/if}
</svg>

<style>
  svg {
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
