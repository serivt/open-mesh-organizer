<script lang="ts">
  import { formatBytes } from '../lib/format';
  import type { FolderNode, Selection } from '../lib/types';
  import FolderTree from './FolderTree.svelte';

  interface Props {
    nodes: FolderNode[];
    rootId: number;
    depth: number;
    selection: Selection;
    onselect: (s: Selection) => void;
    /** Tag every model in a folder, subfolders included. */
    ontag: (rootId: number, dir: string, name: string) => void;
    onmenu: (e: MouseEvent, rootId: number, node: FolderNode) => void;
  }

  let { nodes, rootId, depth, selection, onselect, ontag, onmenu }: Props = $props();
  let expanded = $state<Record<string, boolean>>({});
</script>

{#each nodes as node (node.path)}
  {@const open = expanded[node.path] ?? false}
  <div class="item">
    <button
      class="row"
      class:selected={selection.rootId === rootId && selection.dir === node.path}
      style:padding-left="{depth * 12 + 6}px"
      onclick={() => onselect({ rootId, dir: node.path })}
      ondblclick={() => (expanded[node.path] = !open)}
      oncontextmenu={(e) => onmenu(e, rootId, node)}
    >
      {#if node.children.length > 0}
        <span
          class="twisty"
          role="presentation"
          onclick={(e) => {
            e.stopPropagation();
            expanded[node.path] = !open;
          }}>{open ? '▾' : '▸'}</span
        >
      {:else}
        <span class="twisty"></span>
      {/if}
      <span class="name">{node.name}</span>
      {#if node.archive}<span class="archive" title="Archive: models are read without extracting it"
          >{node.name.split('.').pop()?.toUpperCase()}</span
        >{/if}
      <span class="size">{formatBytes(node.size)}</span>
      <span class="count">{node.count}</span>
    </button>
    {#if node.count > 0}
      <button
        class="tag"
        title="Tag all {node.count} models in this folder"
        onclick={() => ontag(rootId, node.path, node.name)}>#</button
      >
    {/if}
  </div>
  {#if open}
    <FolderTree nodes={node.children} {rootId} depth={depth + 1} {selection} {onselect} {ontag} {onmenu} />
  {/if}
{/each}

<style>
  .item {
    position: relative;
  }

  .tag {
    position: absolute;
    right: 4px;
    top: 3px;
    border: none;
    padding: 0 6px;
    font-weight: 700;
    color: var(--muted);
    visibility: hidden;
  }

  .tag:hover {
    color: var(--accent);
  }

  .item:hover .tag {
    visibility: visible;
  }

  .item:hover :global(.count),
  .item:hover :global(.size) {
    visibility: hidden;
  }

  .archive {
    flex: none;
    padding: 0 3px;
    border-radius: 3px;
    font-size: 9px;
    font-weight: 600;
    color: var(--muted);
    border: 1px solid var(--border);
  }

  .twisty {
    width: 10px;
    flex: none;
    color: var(--muted);
    font-size: 10px;
  }
</style>
