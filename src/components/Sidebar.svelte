<script lang="ts">
  import type { Snippet } from 'svelte';
  import { formatBytes } from '../lib/format';
  import { revealLabel } from '../lib/platform';
  import type { DuplicateStats, FolderNode, Menu, MenuItem, Root, Selection } from '../lib/types';
  import ContextMenu from './ContextMenu.svelte';
  import FolderTree from './FolderTree.svelte';

  interface Props {
    roots: Root[];
    trees: Record<number, FolderNode>;
    selection: Selection;
    /** Favorite models on disk. */
    favoriteCount: number;
    /** Identical copies on disk. */
    duplicates: DuplicateStats;
    onselect: (s: Selection) => void;
    onadd: () => void;
    onremove: (root: Root) => void;
    /** Tag every model in a folder, subfolders included ('' = whole root). */
    ontag: (rootId: number, dir: string, name: string) => void;
    onreveal: (rootId: number, dir: string) => void;
    onrescan: (rootId: number) => void;
    /** Group every model in a folder, subfolders included. */
    ongroup: (rootId: number, dir: string, name: string) => void;
    /** Offer groups for models whose names share a stem. */
    onsuggest: (rootId: number, dir: string, name: string) => void;
    /** Rendered below the folders (the tag list). */
    children?: Snippet;
    /** Pinned below the rest with its own scroll (the tag list). */
    bottom?: Snippet;
  }

  let {
    roots,
    trees,
    selection,
    favoriteCount,
    duplicates,
    onselect,
    onadd,
    onremove,
    ontag,
    onreveal,
    onrescan,
    ongroup,
    onsuggest,
    children,
    bottom,
  }: Props = $props();

  let menu = $state.raw<Menu | null>(null);

  /** Roots whose folders are hidden, remembered on this machine; storage may be unavailable. */
  const COLLAPSED_KEY = 'omo.collapsedRoots';
  let collapsed = $state.raw<Set<number>>(loadCollapsed());

  function loadCollapsed(): Set<number> {
    try {
      const saved = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? '[]');
      if (Array.isArray(saved)) return new Set(saved.filter((id) => typeof id === 'number'));
    } catch {
      // Fall through to everything open.
    }
    return new Set();
  }

  function toggleRoot(id: number) {
    const next = new Set(collapsed);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    collapsed = next;
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]));
    } catch {
      // Not remembered, still applied.
    }
  }

  const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  const rootNode = (root: Root): FolderNode => ({
    name: baseName(root.path),
    path: '',
    count: trees[root.id]?.count ?? 0,
    size: trees[root.id]?.size ?? 0,
    archive: false,
    children: [],
  });

  /** Context menu for a folder; `root` is set for the root row itself. */
  function folderMenu(e: MouseEvent, rootId: number, node: FolderNode, root?: Root) {
    e.preventDefault();
    const items: MenuItem[] = [
      {
        label: node.count === 1 ? 'Tag 1 model…' : `Tag all ${node.count} models…`,
        disabled: node.count === 0,
        run: () => ontag(rootId, node.path, node.name),
      },
      {
        label: `Group all ${node.count} models…`,
        disabled: node.count < 2,
        run: () => ongroup(rootId, node.path, node.name),
      },
      { label: 'Suggest groups…', disabled: node.count < 2, run: () => onsuggest(rootId, node.path, node.name) },
      'separator',
      { label: revealLabel, run: () => onreveal(rootId, node.path) },
      { label: 'Rescan', run: () => onrescan(rootId) },
    ];
    if (root) items.push('separator', { label: 'Remove from library…', danger: true, run: () => onremove(root) });
    menu = { x: e.clientX, y: e.clientY, items };
  }

  const total = $derived(Object.values(trees).reduce((n, t) => n + t.count, 0));
  const totalSize = $derived(Object.values(trees).reduce((n, t) => n + t.size, 0));
</script>

<aside>
  <div class="scroll">
    <div class="section">
      <span>Folders</span>
      <button class="add" onclick={onadd} title="Add folder">+</button>
    </div>

    <button
      class="row"
      class:selected={selection.rootId === null && !selection.favorites && !selection.duplicates}
      onclick={() => onselect({ rootId: null, dir: null })}
    >
      <span class="name">All models</span>
      <span class="size">{formatBytes(totalSize)}</span>
      <span class="count">{total}</span>
    </button>

    <button
      class="row"
      class:selected={selection.favorites}
      onclick={() => onselect({ rootId: null, dir: null, favorites: true })}
    >
      <span class="name"><span class="star">★</span> Favorites</span>
      <span class="count">{favoriteCount}</span>
    </button>

    <button
      class="row"
      class:selected={selection.duplicates}
      title="Identical files in more than one place; the size is what the extra copies take"
      onclick={() => onselect({ rootId: null, dir: null, duplicates: true })}
    >
      <span class="name"><span class="copies">⧉</span> Duplicates</span>
      {#if duplicates.count > 0}<span class="size">{formatBytes(duplicates.wasted)}</span>{/if}
      <span class="count">{duplicates.count}</span>
    </button>

    {#each roots as root (root.id)}
      <div class="root">
        <button
          class="row"
          class:selected={selection.rootId === root.id && !selection.dir}
          title={root.path}
          onclick={() => onselect({ rootId: root.id, dir: null })}
          ondblclick={() => toggleRoot(root.id)}
          oncontextmenu={(e) => folderMenu(e, root.id, rootNode(root), root)}
        >
          {#if (trees[root.id]?.children.length ?? 0) > 0}
            <span
              class="twisty"
              role="button"
              tabindex="-1"
              title={collapsed.has(root.id) ? 'Show folders' : 'Hide folders'}
              onclick={(e) => {
                e.stopPropagation();
                toggleRoot(root.id);
              }}
              onkeydown={() => {}}>{collapsed.has(root.id) ? '▸' : '▾'}</span
            >
          {:else}
            <span class="twisty"></span>
          {/if}
          <span class="name">{baseName(root.path)}</span>
          <span class="size">{formatBytes(trees[root.id]?.size ?? 0)}</span>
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
      {#if trees[root.id] && !collapsed.has(root.id)}
        <FolderTree nodes={trees[root.id].children} rootId={root.id} depth={1} {selection} {onselect} {ontag} onmenu={folderMenu} />
      {/if}
    {/each}

    {@render children?.()}
  </div>
  {#if bottom}
    <div class="bottom">{@render bottom()}</div>
  {/if}
</aside>

{#if menu}
  <ContextMenu {...menu} onclose={() => (menu = null)} />
{/if}

<style>
  /* Folders and tags each scroll on their own; a long tag list shrinks first. */
  aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
    border-right: 1px solid var(--border);
    background: var(--panel);
  }

  .scroll {
    flex: 0 1 auto;
    min-height: 80px;
    overflow-y: auto;
    padding: 8px 8px 0;
  }

  .bottom {
    flex: 0 3 auto;
    min-height: 140px;
    display: flex;
    flex-direction: column;
    padding: 0 8px 8px;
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

  .twisty {
    width: 10px;
    flex: none;
    color: var(--muted);
    font-size: 10px;
    font-weight: 400;
  }

  .star {
    color: var(--favorite);
  }

  .copies {
    color: var(--muted);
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

  .root:hover .count,
  .root:hover .size {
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

  :global(aside .row .count),
  :global(aside .row .size) {
    color: var(--muted);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  :global(aside .row .size) {
    opacity: 0.75;
  }
</style>
