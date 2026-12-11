<script lang="ts">
  import { tagColor } from '../lib/tags';
  import type { Tag } from '../lib/types';

  interface Props {
    tags: Tag[];
    /** Tags the grid is filtered by. */
    active: number[];
    ontoggle: (id: number) => void;
    oncreate: (name: string) => void;
    onrename: (id: number, name: string) => void;
    ondelete: (tag: Tag) => void;
  }

  let { tags, active, ontoggle, oncreate, onrename, ondelete }: Props = $props();

  let creating = $state(false);
  let editing = $state<number | null>(null);
  /** Narrows the list; active tag filters still apply while hidden. */
  let query = $state('');

  const shown = $derived(tags.filter((t) => t.name.toLowerCase().includes(query.trim().toLowerCase())));

  /** Commits an inline edit on Enter or blur; Escape cancels. */
  function field(node: HTMLInputElement, commit: (value: string) => void) {
    node.focus();
    node.select();
    let done = false;
    const finish = (save: boolean) => {
      if (done) return;
      done = true;
      const value = node.value.trim();
      if (save && value) commit(value);
      creating = false;
      editing = null;
    };
    const onkey = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === 'Enter') finish(true);
      else if (e.key === 'Escape') finish(false);
    };
    const onblur = () => finish(true);
    node.addEventListener('keydown', onkey);
    node.addEventListener('blur', onblur);
    return {
      destroy() {
        node.removeEventListener('keydown', onkey);
        node.removeEventListener('blur', onblur);
      },
    };
  }
</script>

<div class="tags">
  <div class="section">
    <span>Tags</span>
    <button class="add" onclick={() => (creating = true)} title="New tag">+</button>
  </div>

  {#if tags.length > 0}
    <input
      class="search"
      type="search"
      placeholder="Find a tag…"
      bind:value={query}
      onkeydown={(e) => {
        // Keep keys away from the grid and the global shortcuts.
        e.stopPropagation();
        if (e.key === 'Escape') {
          query = '';
          e.currentTarget.blur();
        }
      }}
    />
  {/if}

  {#if creating}
    <input class="edit" placeholder="Tag name" use:field={oncreate} />
  {/if}

  <div class="list">
    {#each shown as tag (tag.id)}
      {#if editing === tag.id}
        <input class="edit" value={tag.name} use:field={(name) => onrename(tag.id, name)} />
      {:else}
        <div class="item">
          <button
            class="row"
            class:selected={active.includes(tag.id)}
            title="Click to filter, double-click to rename"
            onclick={() => ontoggle(tag.id)}
            ondblclick={() => (editing = tag.id)}
          >
            <span class="dot" style:background={tagColor(tag.id)}></span>
            <span class="name">{tag.name}</span>
            <span class="count">{tag.count}</span>
          </button>
          <button class="remove" title="Delete tag" onclick={() => ondelete(tag)}>×</button>
        </div>
      {/if}
    {:else}
      {#if tags.length > 0}
        <p class="hint">No tags match.</p>
      {:else if !creating}
        <p class="hint">Select models and press T to tag them.</p>
      {/if}
    {/each}
  </div>
</div>

<style>
  .section {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 6px 8px;
    color: var(--muted);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }

  .add {
    padding: 0 8px;
    font-size: 15px;
    line-height: 20px;
  }

  .item {
    position: relative;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
  }

  .remove {
    position: absolute;
    right: 4px;
    top: 3px;
    border: none;
    padding: 0 6px;
    visibility: hidden;
    color: var(--muted);
  }

  .item:hover .remove {
    visibility: visible;
  }

  .item:hover .count {
    visibility: hidden;
  }

  .edit {
    width: 100%;
    margin: 2px 0;
    padding: 4px 6px;
    font: inherit;
    color: var(--text);
    background: var(--card);
    border: 1px solid var(--accent);
    border-radius: 5px;
    outline: none;
  }

  /* Fills the space the sidebar leaves it; only the list scrolls. */
  .tags {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .list {
    min-height: 0;
    overflow-y: auto;
  }

  .search {
    margin: 0 0 4px;
    padding: 2px 6px;
    font: inherit;
    font-size: 11px;
    color: var(--text);
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 5px;
    outline: none;
  }

  .search:focus {
    border-color: var(--accent);
  }

  .hint {
    margin: 0;
    padding: 2px 6px;
    color: var(--muted);
    font-size: 12px;
  }
</style>
