<script lang="ts">
  import type { FolderNode, Selection } from '../lib/types';
  import FolderTree from './FolderTree.svelte';

  interface Props {
    nodes: FolderNode[];
    rootId: number;
    depth: number;
    selection: Selection;
    onselect: (s: Selection) => void;
  }

  let { nodes, rootId, depth, selection, onselect }: Props = $props();
  let expanded = $state<Record<string, boolean>>({});
</script>

{#each nodes as node (node.path)}
  {@const open = expanded[node.path] ?? false}
  <button
    class="row"
    class:selected={selection.rootId === rootId && selection.dir === node.path}
    style:padding-left="{depth * 12 + 6}px"
    onclick={() => onselect({ rootId, dir: node.path })}
    ondblclick={() => (expanded[node.path] = !open)}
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
    <span class="count">{node.count}</span>
  </button>
  {#if open}
    <FolderTree nodes={node.children} {rootId} depth={depth + 1} {selection} {onselect} />
  {/if}
{/each}

<style>
  .twisty {
    width: 10px;
    flex: none;
    color: var(--muted);
    font-size: 10px;
  }
</style>
