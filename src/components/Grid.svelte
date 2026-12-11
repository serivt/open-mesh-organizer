<script lang="ts">
  import { untrack } from 'svelte';
  import * as api from '../lib/api';
  import { tagColor } from '../lib/tags';
  import type { Filter, ModelSummary, Tag } from '../lib/types';

  interface Props {
    filter: Filter;
    tags: Tag[];
    /** Changes whenever the index changes. */
    version: number;
    /** False while something else (viewer, tag picker) owns the keyboard. */
    active: boolean;
    onopen: (model: ModelSummary) => void;
    /** Asks to edit the tags of these models. */
    ontag: (models: ModelSummary[]) => void;
  }

  let { filter, tags, version, active, onopen, ontag }: Props = $props();

  // Fixed-size cells keep virtualization to simple arithmetic.
  const CELL_W = 168;
  const CELL_H = 212;
  const GAP = 12;
  const PAD = 16;
  const ROW_H = CELL_H + GAP;
  const OVERSCAN_ROWS = 3;
  const PAGE = 120;

  let viewport: HTMLDivElement;
  let width = $state(0);
  let height = $state(0);
  let scrollTop = $state(0);
  let total = $state(0);
  let loaded = $state(false);
  let pages = $state.raw(new Map<number, ModelSummary[]>());
  /** Keyboard cursor. */
  let selected = $state<number | null>(null);
  /** Selected models by id; more than one with Cmd/Ctrl-click. */
  let marked = $state.raw(new Map<number, ModelSummary>());

  const tagsById = $derived(new Map(tags.map((t) => [t.id, t])));
  const filtering = $derived(filter.text.trim() !== '' || filter.tagIds.length > 0);

  const cols = $derived(Math.max(1, Math.floor((width - 2 * PAD + GAP) / (CELL_W + GAP))));
  const rows = $derived(Math.ceil(total / cols));
  const firstRow = $derived(Math.max(0, Math.floor((scrollTop - PAD) / ROW_H) - OVERSCAN_ROWS));
  const lastRow = $derived(Math.min(rows, Math.ceil((scrollTop + height) / ROW_H) + OVERSCAN_ROWS));
  const first = $derived(firstRow * cols);
  const last = $derived(Math.min(total, lastRow * cols));
  const visible = $derived(Array.from({ length: Math.max(0, last - first) }, (_, i) => first + i));

  /** Responses from an older generation (previous folder or index state) are dropped. */
  let generation = 0;
  const inFlight = new Set<number>();

  function neededPages(): number[] {
    if (last <= first) return [0];
    const out = [];
    for (let p = Math.floor(first / PAGE); p <= Math.floor((last - 1) / PAGE); p++) out.push(p);
    return out;
  }

  async function load(list: number[], replace: boolean) {
    const gen = generation;
    list.forEach((p) => inFlight.add(p));
    const query = { rootId: filter.rootId, dir: filter.dir, text: filter.text, tagIds: filter.tagIds };
    try {
      const results = await Promise.all(
        list.map(async (p) => [p, await api.queryModels({ ...query, offset: p * PAGE, limit: PAGE })] as const),
      );
      if (gen !== generation) return;
      // On refresh, swap all visible pages at once so the grid never flashes empty.
      const next = replace ? new Map<number, ModelSummary[]>() : new Map(pages);
      for (const [p, page] of results) {
        next.set(p, page.items);
        total = page.total;
      }
      pages = next;
      loaded = true;
      refreshMarked(results.flatMap(([, page]) => page.items));
    } finally {
      if (gen === generation) list.forEach((p) => inFlight.delete(p));
    }
  }

  /** Keeps selected models' data (e.g. their tags) current after a refresh. */
  function refreshMarked(items: ModelSummary[]) {
    if (marked.size === 0) return;
    const next = new Map(marked);
    for (const m of items) if (next.has(m.id)) next.set(m.id, m);
    marked = next;
  }

  // New folder or search: start from the top with an empty grid.
  $effect(() => {
    filter.rootId;
    filter.dir;
    filter.text;
    filter.tagIds.join();
    untrack(() => {
      generation++;
      inFlight.clear();
      pages = new Map();
      total = 0;
      loaded = false;
      selected = null;
      marked = new Map();
      if (viewport) viewport.scrollTop = 0;
      scrollTop = 0;
      load([0], true);
    });
  });

  // Index changed: refetch what is on screen, keeping the old data meanwhile.
  $effect(() => {
    version;
    untrack(() => {
      generation++;
      inFlight.clear();
      load(neededPages(), true);
    });
  });

  // Scrolled: fetch pages that came into view.
  $effect(() => {
    first;
    last;
    untrack(() => {
      const missing = neededPages().filter((p) => !pages.has(p) && !inFlight.has(p));
      if (missing.length > 0 && loaded) load(missing, false);
    });
  });

  const item = (index: number) => pages.get(Math.floor(index / PAGE))?.[index % PAGE];

  function select(index: number) {
    selected = Math.max(0, Math.min(total - 1, index));
    const m = item(selected);
    marked = m ? new Map([[m.id, m]]) : new Map();
    // Keep the selected row fully visible.
    const top = PAD + Math.floor(selected / cols) * ROW_H;
    if (top < viewport.scrollTop) viewport.scrollTop = top - PAD;
    else if (top + CELL_H > viewport.scrollTop + height) viewport.scrollTop = top + CELL_H + PAD - height;
  }

  function click(e: MouseEvent, index: number, m: ModelSummary) {
    selected = index;
    if (e.metaKey || e.ctrlKey) {
      const next = new Map(marked);
      if (next.has(m.id)) next.delete(m.id);
      else next.set(m.id, m);
      marked = next;
    } else {
      marked = new Map([[m.id, m]]);
    }
  }

  /** Tag button on a card: acts on the whole selection if the card is part of it. */
  function tagCard(index: number, m: ModelSummary) {
    if (!marked.has(m.id)) {
      selected = index;
      marked = new Map([[m.id, m]]);
    }
    ontag([...marked.values()]);
  }

  function open(index: number | null) {
    const m = index === null ? undefined : item(index);
    if (m) onopen(m);
  }

  function onkeydown(e: KeyboardEvent) {
    if (!active || total === 0 || e.target instanceof HTMLInputElement) return;
    const steps: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -cols, ArrowDown: cols };
    if (e.key in steps) {
      e.preventDefault();
      select(selected === null ? 0 : selected + steps[e.key]);
    } else if ((e.key === ' ' || e.key === 'Enter') && selected !== null) {
      e.preventDefault();
      open(selected);
    } else if ((e.key === 't' || e.key === 'T') && marked.size > 0 && !e.metaKey && !e.ctrlKey) {
      e.preventDefault();
      ontag([...marked.values()]);
    }
  }

  function formatDims(d: [number, number, number]) {
    return d.map((v) => (v < 10 ? v.toFixed(1) : Math.round(v).toString())).join(' × ') + ' mm';
  }

  function formatBytes(n: number) {
    if (n < 1024 * 1024) return `${Math.max(1, Math.round(n / 1024))} KB`;
    return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  }
</script>

<svelte:window {onkeydown} />

<div
  class="viewport"
  bind:this={viewport}
  bind:clientWidth={width}
  bind:clientHeight={height}
  onscroll={() => (scrollTop = viewport.scrollTop)}
>
  {#if loaded && total === 0}
    <p class="empty">{filtering ? 'No models match.' : 'No models here yet.'}</p>
  {/if}
  <div class="spacer" style:height="{rows > 0 ? rows * ROW_H - GAP + 2 * PAD : 0}px">
    {#each visible as index (index)}
      {@const m = item(index)}
      <div
        class="cell"
        style:transform="translate({PAD + (index % cols) * (CELL_W + GAP)}px, {PAD + Math.floor(index / cols) * ROW_H}px)"
      >
        {#if m}
          <button
            class="card"
            class:selected={marked.has(m.id)}
            class:cursor={selected === index}
            title={m.relPath}
            onclick={(e) => click(e, index, m)}
            ondblclick={() => open(index)}
          >
            <div class="thumb">
              {#if m.hasThumb && m.hash}
                <img src={api.thumbUrl(m.hash)} alt="" draggable="false" decoding="async" />
              {:else if m.status === 'error'}
                <span class="problem" title={m.error ?? ''}>Can't read file</span>
              {:else}
                <span class="pending"></span>
              {/if}
              <span class="format">{m.format.toUpperCase()}</span>
              <span
                class="tag-button"
                role="button"
                tabindex="-1"
                title="Edit tags (T)"
                onclick={(e) => {
                  e.stopPropagation();
                  tagCard(index, m);
                }}
                ondblclick={(e) => e.stopPropagation()}
                onkeydown={() => {}}>#</span
              >
              {#if m.tagIds.length > 0}
                <span class="chips">
                  {#each m.tagIds.slice(0, 3) as id (id)}
                    {@const tag = tagsById.get(id)}
                    {#if tag}
                      <span class="chip" style:--color={tagColor(id)}>{tag.name}</span>
                    {/if}
                  {/each}
                  {#if m.tagIds.length > 3}
                    <span class="chip more">+{m.tagIds.length - 3}</span>
                  {/if}
                </span>
              {/if}
            </div>
            <div class="name">{m.name}</div>
            <div class="meta">{m.dims ? formatDims(m.dims) : formatBytes(m.size)}</div>
          </button>
        {:else}
          <div class="card placeholder"></div>
        {/if}
      </div>
    {/each}
  </div>
</div>

<style>
  .viewport {
    position: relative;
    height: 100%;
    overflow-y: auto;
  }

  .spacer {
    position: relative;
  }

  .empty {
    position: absolute;
    inset: 40% 0 auto;
    text-align: center;
    color: var(--muted);
  }

  .cell {
    position: absolute;
    top: 0;
    left: 0;
    width: 168px;
    height: 212px;
  }

  .card {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    padding: 6px;
    gap: 2px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--card);
    text-align: left;
  }

  .card:hover {
    background: var(--card);
    border-color: var(--accent);
  }

  .card.selected {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .card.cursor {
    outline: 1px dashed var(--accent);
    outline-offset: 2px;
  }

  .card.selected.cursor {
    outline: none;
  }

  .tag-button {
    position: absolute;
    top: 4px;
    left: 4px;
    width: 20px;
    height: 18px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 3px;
    font-size: 11px;
    font-weight: 700;
    color: var(--muted);
    background: var(--card);
    visibility: hidden;
  }

  .card:hover .tag-button,
  .card.selected .tag-button {
    visibility: visible;
  }

  .tag-button:hover {
    color: var(--accent);
  }

  .chips {
    position: absolute;
    left: 4px;
    right: 4px;
    bottom: 4px;
    display: flex;
    gap: 3px;
    overflow: hidden;
  }

  .chip {
    max-width: 70px;
    padding: 1px 5px;
    border-radius: 8px;
    font-size: 10px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: #fff;
    background: var(--color);
  }

  .chip.more {
    background: var(--muted);
  }

  .placeholder {
    opacity: 0.4;
  }

  .thumb {
    position: relative;
    aspect-ratio: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 5px;
    background: var(--panel);
    overflow: hidden;
  }

  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .format {
    position: absolute;
    top: 4px;
    right: 4px;
    padding: 1px 4px;
    border-radius: 3px;
    font-size: 9px;
    font-weight: 600;
    color: var(--muted);
    background: var(--card);
  }

  .pending {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    border: 2px solid var(--border);
    border-top-color: var(--accent);
    animation: spin 1s linear infinite;
  }

  .problem {
    color: var(--danger);
    font-size: 11px;
  }

  .name {
    margin-top: 4px;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-weight: 500;
  }

  .meta {
    color: var(--muted);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
