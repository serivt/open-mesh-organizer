<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { FolderNode, Root, Selection } from '../lib/types';
  import FolderTree from './FolderTree.svelte';

  interface Props {
    roots: Root[];
    trees: Record<number, FolderNode>;
    selection: Selection;
    onselect: (s: Selection) => void;
    onadd: () => void;
    onremove: (root: Root) => void;
    /** Tag every model in a folder, subfolders included ('' = whole root). */
    ontag: (rootId: number, dir: string, name: string) => void;
    /** Rendered below the folders (the tag list). */
    children?: Snippet;
  }

  let { roots, trees, selection, onselect, onadd, onremove, ontag, children }: Props = $props();

  const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  const total = $derived(Object.values(trees).reduce((n, t) => n + t.count, 0));
</script>

<aside>
  <div class="section">
    <span>Folders</span>
    <button class="add" onclick={onadd} title="Add folder">+</button>
  </div>

  <button
    class="row"
    class:selected={selection.rootId === null}
    onclick={() => onselect({ rootId: null, dir: null })}
  >
    <span class="name">All models</span>
    <span class="count">{total}</span>
  </button>

  {#each roots as root (root.id)}
    <div class="root">
      <button
        class="row"
        class:selected={selection.rootId === root.id && !selection.dir}
        title={root.path}
        onclick={() => onselect({ rootId: root.id, dir: null })}
      >
        <span class="name">{baseName(root.path)}</span>
        <span class="count">{trees[root.id]?.count ?? 0}</span>
      </button>
      {#if (trees[root.id]?.count ?? 0) > 0}
        <button
          class="tag"
          title="Tag all {trees[root.id].count} models in this folder"
          onclick={() => ontag(root.id, '', baseName(root.path))}>#</button
        >
      {/if}
      <button class="remove" title="Remove folder from the library" onclick={() => onremove(root)}>×</button>
    </div>
    {#if trees[root.id]}
      <FolderTree nodes={trees[root.id].children} rootId={root.id} depth={1} {selection} {onselect} {ontag} />
    {/if}
  {/each}

  {@render children?.()}
</aside>

<style>
  aside {
    overflow-y: auto;
    padding: 8px;
    border-right: 1px solid var(--border);
    background: var(--panel);
  }

  .section {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 6px 8px;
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

  .root {
    position: relative;
    margin-top: 6px;
  }

  .root .row {
    font-weight: 600;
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

  .tag {
    position: absolute;
    right: 26px;
    top: 3px;
    border: none;
    padding: 0 6px;
    font-weight: 700;
    visibility: hidden;
    color: var(--muted);
  }

  .tag:hover {
    color: var(--accent);
  }

  .root:hover .remove,
  .root:hover .tag {
    visibility: visible;
  }

  .root:hover .count {
    visibility: hidden;
  }

  :global(aside .row) {
    display: flex;
    width: 100%;
    align-items: center;
    gap: 6px;
    border: none;
    border-radius: 5px;
    padding: 4px 6px;
    text-align: left;
  }

  :global(aside .row.selected) {
    background: var(--accent-soft);
    color: var(--accent);
  }

  :global(aside .row .name) {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  :global(aside .row .count) {
    color: var(--muted);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
</style>
