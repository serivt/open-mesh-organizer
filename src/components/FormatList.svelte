<script lang="ts">
  import type { FormatCount, ModelFormat } from '../lib/types';

  interface Props {
    formats: FormatCount[];
    /** Formats the grid is filtered by; none means all. */
    active: ModelFormat[];
    ontoggle: (format: ModelFormat) => void;
  }

  let { formats, active, ontoggle }: Props = $props();
</script>

<div class="section">Formats</div>

{#each formats as f (f.format)}
  <button
    class="row"
    class:selected={active.includes(f.format)}
    title="Click to show only {f.format.toUpperCase()} files"
    onclick={() => ontoggle(f.format)}
  >
    <span class="name">{f.format.toUpperCase()}</span>
    <span class="count">{f.count}</span>
  </button>
{/each}

<style>
  .section {
    padding: 16px 6px 8px;
    color: var(--muted);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
</style>
