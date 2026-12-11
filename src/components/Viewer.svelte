<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { groupParts, imageUrl, meshUrl, thumbUrl } from '../lib/api';
  import { displayName } from '../lib/format';
  import { groupColor, partColor } from '../lib/groups';
  import type { GroupInfo, ModelSummary, Tag } from '../lib/types';
  import TagChips from './TagChips.svelte';
  import { loadMesh, type MeshData } from '../viewer/meshData';
  import { ModelScene } from '../viewer/scene';

  interface Props {
    model: ModelSummary;
    tags: Tag[];
    /** Pick guide images for the group, starting in the folder of `near`. */
    onaddimages: (group: GroupInfo, near: ModelSummary) => Promise<void>;
    onremoveimage: (group: GroupInfo, name: string) => Promise<void>;
    onclose: () => void;
  }

  let { model, tags, onaddimages, onremoveimage, onclose }: Props = $props();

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
  /** Index of the guide image shown full size. */
  let zoomed = $state<number | null>(null);
  /** Bumped to reload the parts after the group changes. */
  let reload = $state(0);
  /** Supports stored in ChiTuBox projects; kept while moving between parts. */
  let showSupports = $state(true);

  const group = $derived(current.group);
  // Parts are reloaded after an image change; `current` may be an older copy.
  const images = $derived(parts.find((p) => p.id === current.id)?.group?.images ?? group?.images ?? []);
  const index = $derived(parts.findIndex((p) => p.id === current.id));
  const size = $derived.by(() => {
    if (meshes.length === 0) return together ? null : current.dims;
    const min = [0, 1, 2].map((i) => Math.min(...meshes.map((m) => m.min[i])));
    const max = [0, 1, 2].map((i) => Math.max(...meshes.map((m) => m.max[i])));
    return [0, 1, 2].map((i) => max[i] - min[i]);
  });
  const hasSupports = $derived(meshes.some((m) => m.supports));
  const triangles = $derived(
    meshes.length > 0 ? meshes.reduce((n, m) => n + m.triangles, 0) : together ? null : current.triangles,
  );

  onMount(() => {
    scene = new ModelScene(canvas);
    return () => scene?.dispose();
  });

  $effect(() => scene?.setSupportsVisible(showSupports));

  $effect(() => {
    const id = model.group?.id;
    reload;
    if (id === undefined) return;
    let stale = false;
    groupParts(id)
      .then((list) => {
        if (!stale) parts = list;
      })
      .catch(() => {});
    return () => (stale = true);
  });

  /** Changes only when the set of parts does, not when they are reloaded. */
  const partIds = $derived(parts.map((p) => p.id).join());

  $effect(() => {
    // Reloading the parts (e.g. after an image change) must not refetch the meshes.
    const showAll = together && partIds.includes(',');
    current;
    const list = untrack(() => (showAll ? parts : [current]));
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

  async function addImages() {
    if (!group) return;
    await onaddimages(group, current);
    reload++;
  }

  async function removeImage(name: string) {
    if (!group) return;
    await onremoveimage(group, name);
    reload++;
  }

  function zoomStep(delta: number) {
    if (zoomed !== null) zoomed = (zoomed + delta + images.length) % images.length;
  }

  function onkeydown(e: KeyboardEvent) {
    // The grid already handled the key that opened the viewer.
    if (e.defaultPrevented) return;
    if (zoomed !== null) {
      e.preventDefault();
      if (e.key === 'Escape' || e.key === ' ') zoomed = null;
      else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') zoomStep(e.key === 'ArrowRight' ? 1 : -1);
      return;
    }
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
    } else if ((e.key === 's' || e.key === 'S') && hasSupports) {
      showSupports = !showSupports;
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
      </div>
    {/if}
    <button onclick={() => scene?.frame()} title="Frame model (F)">Frame</button>
    <button onclick={onclose} title="Close (Esc or Space)">Close</button>
  </header>

  <div class="body">
    <div class="stage">
      <canvas bind:this={canvas}></canvas>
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

    {#if group && parts.length > 1}
      <!-- Every part of the group; pick one to show it alone. -->
      <aside class="part-list" style:--group={groupColor(group.id)} aria-label="Parts of {group.name}">
        {#each images as name, i (name)}
          <div class="guide">
            <button class="guide-image" onclick={() => (zoomed = i)} title="Guide image: click to enlarge">
              <img src={imageUrl(name)} alt="Guide {i + 1} for {group.name}" draggable="false" />
            </button>
            <button class="guide-remove" onclick={() => removeImage(name)} title="Remove this guide image">×</button>
          </div>
        {/each}
        <button class="add-guide" onclick={addImages} title="Pick pictures to guide assembly">
          + Guide images
        </button>
        <button class="all" class:active={together} onclick={() => (together = true)} title="Show all parts (A)">
          All {parts.length} parts
        </button>
        {#each parts as part, i (part.id)}
          <button
            class="part"
            class:active={!together && part.id === current.id}
            onclick={() => show(part)}
            title={part.relPath}
          >
            <span class="thumb">
              {#if part.hasThumb && part.hash}
                <img src={thumbUrl(part.hash)} alt="" draggable="false" decoding="async" />
              {/if}
              {#if together}
                <span class="swatch" style:background={partColor(i)}></span>
              {/if}
            </span>
            <span class="part-name">{displayName(part.name)}</span>
          </button>
        {/each}
      </aside>
    {/if}
  </div>

  {#if zoomed !== null && images[zoomed]}
    <div class="zoom" role="presentation" onclick={() => (zoomed = null)}>
      <img src={imageUrl(images[zoomed])} alt="Guide {zoomed + 1} for {group?.name}" />
      {#if images.length > 1}
        <button
          class="zoom-nav prev"
          onclick={(e) => {
            e.stopPropagation();
            zoomStep(-1);
          }}
          title="Previous image (←)">‹</button
        >
        <button
          class="zoom-nav next"
          onclick={(e) => {
            e.stopPropagation();
            zoomStep(1);
          }}
          title="Next image (→)">›</button
        >
        <span class="zoom-count">{zoomed + 1} / {images.length}</span>
      {/if}
    </div>
  {/if}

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
    {#if hasSupports}
      <label class="toggle" title="Show supports (S)">
        <input type="checkbox" bind:checked={showSupports} />
        Supports
      </label>
    {/if}
    <span class="hint">
      Drag to rotate · Scroll to zoom · Right-drag to pan · F to frame{parts.length > 1
        ? ' · ←/→ parts · A all parts'
        : ''}{hasSupports ? ' · S supports' : ''}
    </span>
  </footer>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 10;
    display: grid;
    grid-template-rows: 44px minmax(0, 1fr) 36px;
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

  .body {
    display: flex;
    min-height: 0;
  }

  .stage {
    position: relative;
    flex: 1;
    min-width: 0;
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

  .toggle {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--text);
    cursor: pointer;
  }

  .toggle input {
    margin: 0;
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

  .part-label {
    max-width: 180px;
    padding: 0 4px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-variant-numeric: tabular-nums;
  }

  .part-list {
    width: 132px;
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px;
    overflow-y: auto;
    border-left: 1px solid var(--border);
    background: var(--panel);
  }

  .part-list button {
    flex: none;
    border-radius: 6px;
  }

  .part-list button.active {
    border-color: var(--group);
    box-shadow: 0 0 0 1px var(--group);
  }

  .all,
  .add-guide {
    padding: 4px 6px;
    font-size: 12px;
  }

  .add-guide {
    border-style: dashed;
    color: var(--muted);
  }

  .guide {
    position: relative;
    flex: none;
  }

  .guide-image {
    width: 100%;
    padding: 0;
    overflow: hidden;
    background: var(--card);
    cursor: zoom-in;
  }

  .guide-image img {
    display: block;
    width: 100%;
    max-height: 110px;
    object-fit: contain;
  }

  .part-list .guide-remove {
    position: absolute;
    top: 3px;
    right: 3px;
    width: 18px;
    height: 18px;
    padding: 0;
    border-radius: 9px;
    font-size: 12px;
    line-height: 16px;
    color: #fff;
    background: #0009;
    visibility: hidden;
  }

  .guide:hover .guide-remove {
    visibility: visible;
  }

  .zoom {
    position: fixed;
    inset: 0;
    z-index: 30;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    background: #000c;
    cursor: zoom-out;
  }

  .zoom img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  .zoom-nav {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    padding: 8px 14px;
    font-size: 24px;
    color: #fff;
    background: #0006;
    border-color: #fff3;
  }

  .zoom-nav.prev {
    left: 16px;
  }

  .zoom-nav.next {
    right: 16px;
  }

  .zoom-count {
    position: absolute;
    bottom: 14px;
    color: #fffc;
    font-size: 12px;
  }

  .part {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 4px;
    text-align: left;
  }

  .part .thumb {
    position: relative;
    aspect-ratio: 1;
    border-radius: 4px;
    background: var(--card);
    overflow: hidden;
  }

  .part img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .part-name {
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* In "all parts", the part's color in the scene. */
  .swatch {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    box-shadow: 0 0 0 1px #0003;
  }
</style>
