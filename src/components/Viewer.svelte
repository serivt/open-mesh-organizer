<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { groupParts, meshUrl } from '../lib/api';
  import { displayName } from '../lib/format';
  import { groupColor, partColor } from '../lib/groups';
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
  /** The part on screen; arrows move through the rest of its group. */
  let current = $state.raw(untrack(() => model));
  /** Every part of the group on disk, by name; empty for an ungrouped model. */
  let parts = $state.raw<ModelSummary[]>([]);
  /** All parts at once, each in its own color. */
  let together = $state(false);
  let meshes = $state.raw<MeshData[]>([]);
  /** Fraction loaded, or null while the size is unknown (e.g. Rust still parsing). */
  let progress = $state<number | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  const group = $derived(current.group);
  const index = $derived(parts.findIndex((p) => p.id === current.id));
  const size = $derived.by(() => {
    if (meshes.length === 0) return together ? null : current.dims;
    const min = [0, 1, 2].map((i) => Math.min(...meshes.map((m) => m.min[i])));
    const max = [0, 1, 2].map((i) => Math.max(...meshes.map((m) => m.max[i])));
    return [0, 1, 2].map((i) => max[i] - min[i]);
  });
  const triangles = $derived(
    meshes.length > 0 ? meshes.reduce((n, m) => n + m.triangles, 0) : together ? null : current.triangles,
  );

  onMount(() => {
    scene = new ModelScene(canvas);
    return () => scene?.dispose();
  });

  $effect(() => {
    const id = model.group?.id;
    parts = [];
    if (id === undefined) return;
    let stale = false;
    groupParts(id)
      .then((list) => {
        if (!stale) parts = list;
      })
      .catch(() => {});
    return () => (stale = true);
  });

  $effect(() => {
    const list = together && parts.length > 1 ? parts : [current];
    const colored = list.length > 1;
    const abort = new AbortController();
    loading = true;
    error = null;
    progress = null;
    meshes = [];
    const loaded = list.map(() => 0);
    const totals: (number | null)[] = list.map(() => null);
    const report = () => {
      const known = totals.every((t) => t !== null);
      const total = totals.reduce<number>((n, t) => n + (t ?? 0), 0);
      progress = known && total > 0 ? loaded.reduce((n, l) => n + l, 0) / total : null;
    };
    Promise.all(
      list.map((m, i) =>
        loadMesh(
          meshUrl(m.id),
          (l, t) => {
            loaded[i] = l;
            totals[i] = t;
            report();
          },
          abort.signal,
        ),
      ),
    )
      .then((data) => {
        meshes = data;
        scene?.setParts(data.map((d, i) => ({ data: d, color: colored ? partColor(i) : undefined })));
      })
      .catch((e) => {
        if (!abort.signal.aborted) error = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!abort.signal.aborted) loading = false;
      });
    return () => abort.abort();
  });

  function step(delta: number) {
    if (parts.length < 2) return;
    together = false;
    current = parts[(Math.max(index, 0) + delta + parts.length) % parts.length];
  }

  function show(part: ModelSummary) {
    together = false;
    current = part;
  }

  function onkeydown(e: KeyboardEvent) {
    // The grid already handled the key that opened the viewer.
    if (e.defaultPrevented) return;
    if (e.key === 'Escape' || e.key === ' ') {
      e.preventDefault();
      onclose();
    } else if (e.key === 'f' || e.key === 'F') {
      scene?.frame();
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      e.preventDefault();
      step(e.key === 'ArrowRight' ? 1 : -1);
    } else if ((e.key === 'a' || e.key === 'A') && parts.length > 1) {
      together = !together;
    }
  }

  const mm = (v: number) => (v < 10 ? v.toFixed(2) : v.toFixed(1));
</script>

<svelte:window {onkeydown} />

<div class="overlay" role="dialog" aria-modal="true" aria-label={displayName(current.name)}>
  <header>
    <div class="title">
      {#if together && group}
        <strong>{group.name}</strong>
        <span class="path">All {parts.length} parts</span>
      {:else}
        <strong>{displayName(current.name)}</strong>
        <span class="path">{current.relPath}</span>
      {/if}
    </div>
    {#if !together && current.tagIds.length > 0}
      <div class="tags"><TagChips tagIds={current.tagIds} {tagsById} /></div>
    {/if}
    {#if group && parts.length > 1}
      <div class="parts" style:--group={groupColor(group.id)}>
        <button onclick={() => step(-1)} title="Previous part (←)">‹</button>
        <span class="part-label" title={group.name}>
          {together ? `${group.name}` : `Part ${index + 1} of ${parts.length}`}
        </span>
        <button onclick={() => step(1)} title="Next part (→)">›</button>
        <button class:active={together} onclick={() => (together = !together)} title="Show all parts together (A)">
          All parts
        </button>
      </div>
    {/if}
    <button onclick={() => scene?.frame()} title="Frame model (F)">Frame</button>
    <button onclick={onclose} title="Close (Esc or Space)">Close</button>
  </header>

  <div class="stage">
    <canvas bind:this={canvas}></canvas>
    {#if together && meshes.length > 1}
      <ul class="legend">
        {#each parts as part, i (part.id)}
          <li>
            <button onclick={() => show(part)} title="Show only this part">
              <span class="swatch" style:background={partColor(i)}></span>
              {displayName(part.name)}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    {#if loading}
      <div class="center">
        {#if progress === null}
          <span>Reading file{together ? 's' : ''}…</span>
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
    <span class="hint">
      Drag to rotate · Scroll to zoom · Right-drag to pan · F to frame{parts.length > 1
        ? ' · ←/→ parts · A all parts'
        : ''}
    </span>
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

  .parts {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-left: 8px;
    border-left: 3px solid var(--group);
  }

  .parts button {
    padding: 2px 8px;
  }

  .parts button.active {
    border-color: var(--group);
    color: var(--group);
  }

  .part-label {
    max-width: 180px;
    padding: 0 4px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-variant-numeric: tabular-nums;
  }

  .legend {
    position: absolute;
    top: 10px;
    left: 10px;
    max-height: calc(100% - 20px);
    margin: 0;
    padding: 6px;
    list-style: none;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
  }

  .legend button {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 2px 6px;
    border: none;
    text-align: left;
  }

  .swatch {
    width: 10px;
    height: 10px;
    border-radius: 2px;
    flex: none;
  }
</style>
