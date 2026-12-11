<script lang="ts">
  import type { SortKey } from '../lib/types';

  interface Props {
    sort: SortKey;
    descending: boolean;
    onchange: (sort: SortKey, descending: boolean) => void;
    /** Show each group as one stacked card. */
    collapse: boolean;
    oncollapse: (collapse: boolean) => void;
    /** Set when the view has its own order, shown instead of the sort controls. */
    fixedOrder?: string | null;
  }

  let { sort, descending, onchange, collapse, oncollapse, fixedOrder = null }: Props = $props();

  const LABELS: Record<SortKey, string> = { name: 'Name', size: 'Size', modified: 'Date modified' };
  /** Direction picked when switching to a key: A to Z, largest first, newest first. */
  const DESCENDING_FIRST: Record<SortKey, boolean> = { name: false, size: true, modified: true };

  /** Ascending and descending wording per key. */
  const DIRECTIONS: Record<SortKey, [string, string]> = {
    name: ['A to Z', 'Z to A'],
    size: ['Smallest first', 'Largest first'],
    modified: ['Oldest first', 'Newest first'],
  };
</script>

<div class="bar">
  <label class="stack" title="Show each group of parts as one card">
    <input type="checkbox" checked={collapse} onchange={(e) => oncollapse(e.currentTarget.checked)} />
    <span>Stack groups</span>
  </label>
  {#if fixedOrder}
    <span class="fixed">{fixedOrder}</span>
  {:else}
    <label>
      <span>Sort by</span>
      <select
        value={sort}
        onchange={(e) => {
          const key = e.currentTarget.value as SortKey;
          onchange(key, DESCENDING_FIRST[key]);
        }}
      >
        {#each Object.entries(LABELS) as [key, label] (key)}
          <option value={key}>{label}</option>
        {/each}
      </select>
    </label>
    <button class="direction" title="Reverse order" onclick={() => onchange(sort, !descending)}>
      {descending ? '↓' : '↑'}
      {DIRECTIONS[sort][descending ? 1 : 0]}
    </button>
  {/if}
</div>

<style>
  .bar {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 0 16px;
    border-bottom: 1px solid var(--border);
    color: var(--muted);
    font-size: 12px;
  }

  label {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .stack {
    margin-right: auto;
    cursor: pointer;
  }

  select {
    padding: 2px 4px;
    font: inherit;
    color: var(--text);
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 5px;
  }

  .direction {
    padding: 2px 8px;
    font-size: 12px;
  }
</style>
