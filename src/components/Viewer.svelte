<script lang="ts">
  import { onMount } from 'svelte';
  import { meshUrl } from '../lib/api';
  import { displayName } from '../lib/format';
  import type { ModelSummary, Tag } from '../lib/types';
  import TagChips from './TagChips.svelte';
  import { loadMesh, type MeshData } from '../viewer/meshData';
  import { ModelScene } from '../viewer/scene';

  interface Props {
    model: ModelSummary;
    tags: Tag[];
    onclose: () => void;
  }

  let { model, tags, onclose }: Props = $props();

  const tagsById = $derived(new Map(tags.map((t) => [t.id, t])));

  let canvas: HTMLCanvasElement;
  let scene: ModelScene | null = null;
  let mesh = $state.raw<MeshData | null>(null);
  /** Fraction loaded, or null while the size is unknown (e.g. Rust still parsing). */
  let progress = $state<number | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  const size = $derived(mesh ? ([0, 1, 2].map((i) => mesh!.max[i] - mesh!.min[i]) as number[]) : model.dims);
  const triangles = $derived(mesh?.triangles ?? model.triangles);

  onMount(() => {
    scene = new ModelScene(canvas);
    return () => scene?.dispose();
  });

  $effect(() => {
    const id = model.id;
    const abort = new AbortController();
    loading = true;
    error = null;
    progress = null;
    loadMesh(meshUrl(id), (loaded, total) => (progress = total ? loaded / total : null), abort.signal)
      .then((data) => {
        mesh = data;
        scene?.setMesh(data);
      })
      .catch((e) => {
        if (!abort.signal.aborted) error = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!abort.signal.aborted) loading = false;
      });
    return () => abort.abort();
  });

  function onkeydown(e: KeyboardEvent) {
    // The grid already handled the key that opened the viewer.
    if (e.defaultPrevented) return;
    if (e.key === 'Escape' || e.key === ' ') {
      e.preventDefault();
      onclose();
    } else if (e.key === 'f' || e.key === 'F') {
      scene?.frame();
    }
  }

  const mm = (v: number) => (v < 10 ? v.toFixed(2) : v.toFixed(1));
</script>

<svelte:window {onkeydown} />

<div class="overlay" role="dialog" aria-modal="true" aria-label={displayName(model.name)}>
  <header>
    <div class="title">
      <strong>{displayName(model.name)}</strong>
      <span class="path">{model.relPath}</span>
    </div>
    {#if model.tagIds.length > 0}
      <div class="tags"><TagChips tagIds={model.tagIds} {tagsById} /></div>
    {/if}
    <button onclick={() => scene?.frame()} title="Frame model (F)">Frame</button>
    <button onclick={onclose} title="Close (Esc or Space)">Close</button>
  </header>

  <div class="stage">
    <canvas bind:this={canvas}></canvas>
    {#if loading}
      <div class="center">
        {#if progress === null}
          <span>Reading file…</span>
          <progress></progress>
        {:else}
          <span>Loading {Math.round(progress * 100)}%</span>
          <progress max="1" value={progress}></progress>
        {/if}
      </div>
    {:else if error}
      <div class="center error">{error}</div>
    {/if}
  </div>

  <footer>
    {#if size}
      <span class="dims">
        <span><b class="x">X</b> {mm(size[0])}</span>
        <span><b class="y">Y</b> {mm(size[1])}</span>
        <span><b class="z">Z</b> {mm(size[2])}</span>
        <span>mm</span>
      </span>
    {/if}
    {#if triangles}
      <span>{triangles.toLocaleString()} triangles</span>
    {/if}
    <span class="hint">Drag to rotate · Scroll to zoom · Right-drag to pan · F to frame</span>
  </footer>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 10;
    display: grid;
    grid-template-rows: 44px 1fr 36px;
    background: var(--bg);
  }

  header,
  footer {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 14px;
    background: var(--panel);
    border-color: var(--border);
    border-style: solid;
    border-width: 0;
  }

  header {
    border-bottom-width: 1px;
  }

  footer {
    border-top-width: 1px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }

  .title {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 10px;
    align-items: baseline;
    white-space: nowrap;
    overflow: hidden;
  }

  .tags {
    flex: 0 1 auto;
    min-width: 0;
    max-width: 40%;
  }

  .path {
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .stage {
    position: relative;
    min-height: 0;
    overflow: hidden;
  }

  canvas {
    display: block;
    width: 100%;
    height: 100%;
  }

  .center {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    color: var(--muted);
    pointer-events: none;
  }

  .center progress {
    width: 220px;
  }

  .error {
    color: var(--danger);
  }

  .dims {
    display: flex;
    gap: 12px;
    color: var(--text);
  }

  .x {
    color: #e0605a;
  }

  .y {
    color: #5bb86a;
  }

  .z {
    color: #5a8ee0;
  }

  .hint {
    margin-left: auto;
  }
</style>
