<script lang="ts">
  import { untrack } from 'svelte';
  import * as api from '../lib/api';
  import { displayName, formatBytes } from '../lib/format';
  import { groupColor } from '../lib/groups';
  import { isTrashKey, modKey, revealLabel, trashHint, trashName } from '../lib/platform';
  import ContextMenu from './ContextMenu.svelte';
  import TagChips from './TagChips.svelte';
  import type { App, Filter, GroupInfo, Menu, MenuItem, ModelActions, ModelSummary, Tag } from '../lib/types';

  interface Props {
    filter: Filter;
    tags: Tag[];
    /** Programs saved to open models with. */
    apps: App[];
    /** Changes whenever the index changes. */
    version: number;
    /** False while something else (viewer, a dialog) owns the keyboard. */
    active: boolean;
    actions: ModelActions;
  }

  let { filter, tags, apps, version, active, actions }: Props = $props();

  // Fixed-size cells keep virtualization to simple arithmetic.
  const CELL_W = 168;
  const CELL_H = 232;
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
  let menu = $state.raw<Menu | null>(null);
  /** Groups shown in full while groups are collapsed. */
  let expanded = $state.raw(new Set<number>());
  /** Group under the mouse; its other parts are highlighted. */
  let hoverGroup = $state<number | null>(null);

  const tagsById = $derived(new Map(tags.map((t) => [t.id, t])));
  const filtering = $derived(filter.text.trim() !== '' || filter.tagIds.length > 0 || filter.formats.length > 0);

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
    const query = {
      rootId: filter.rootId,
      dir: filter.dir,
      text: filter.text,
      tagIds: filter.tagIds,
      favorites: filter.favorites ?? false,
      duplicates: filter.duplicates ?? false,
      formats: filter.formats,
      sort: filter.sort,
      descending: filter.descending,
      collapseGroups: filter.collapseGroups,
      expanded: [...expanded],
    };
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
    filter.favorites;
    filter.duplicates;
    filter.formats.join();
    filter.sort;
    filter.descending;
    filter.collapseGroups;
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

  // Index changed or a group opened or closed: refetch what is on screen,
  // keeping the old data meanwhile.
  $effect(() => {
    version;
    expanded;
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
    actions.tag([...marked.values()]);
  }

  function open(index: number | null) {
    const m = index === null ? undefined : item(index);
    if (m) actions.open(m);
  }

  function toggleExpanded(group: GroupInfo) {
    const next = new Set(expanded);
    if (next.has(group.id)) next.delete(group.id);
    else next.add(group.id);
    expanded = next;
  }

  /** A collapsed group shows only its first part, standing for all of them. */
  const isStack = (m: ModelSummary) =>
    filter.collapseGroups && m.group !== null && m.group.inView > 1 && !expanded.has(m.group.id);

  /** Selects the loaded parts of a group; they are contiguous, so all are usually loaded. */
  function selectGroup(group: GroupInfo) {
    const next = new Map<number, ModelSummary>();
    for (const page of pages.values()) for (const m of page) if (m.group?.id === group.id) next.set(m.id, m);
    marked = next;
  }

  /** Marks the models as favorites, or unmarks them if all already are. */
  function toggleFavorite(models: ModelSummary[]) {
    actions.setFavorite(models, !models.every((m) => m.favorite));
  }

  /** Star on a card: acts on the whole selection if the card is part of it. */
  function starCard(index: number, m: ModelSummary) {
    if (!marked.has(m.id)) {
      selected = index;
      marked = new Map([[m.id, m]]);
    }
    toggleFavorite([...marked.values()]);
  }

  async function trash(models: ModelSummary[]) {
    if (await actions.trash(models)) marked = new Map();
  }

  /** Right-click acts on the whole selection if the card is part of it, like a file manager. */
  function contextmenu(e: MouseEvent, index: number, m: ModelSummary) {
    e.preventDefault();
    if (!marked.has(m.id)) {
      selected = index;
      marked = new Map([[m.id, m]]);
    }
    const models = [...marked.values()];
    const one = models.length === 1 ? models[0] : null;
    // Models inside archives are read in place; changing them would rewrite the archive.
    const archived = models.some((x) => x.archive !== null);
    const count = models.length > 1 ? ` ${models.length} models` : '';
    // Group entries apply when the selection is within one group.
    const groups = new Set(models.map((x) => x.group?.id ?? null));
    const group = groups.size === 1 ? models[0].group : null;
    const groupItems: MenuItem[] = [
      { label: models.length > 1 ? 'Group…' : 'Add to group…', hint: `${modKey}G`, run: () => actions.group(models) },
    ];
    if (models.some((x) => x.group)) {
      groupItems.push({ label: 'Remove from group', run: () => actions.removeFromGroup(models) });
    }
    if (group) {
      groupItems.push(
        { label: `Select all ${group.size} parts`, run: () => selectGroup(group) },
        { label: `Rename group “${group.name}”…`, run: () => actions.renameGroup(group) },
        { label: 'Add guide images to group…', run: () => actions.addGroupImages(group, models[0]) },
        ...(group.images.length > 0
          ? [
              {
                label: `Remove all ${group.images.length} group guide images`,
                run: () => actions.removeGroupImage(group),
              },
            ]
          : []),
        { label: `Ungroup “${group.name}”`, run: () => actions.dissolveGroup(group) },
      );
    }
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: 'Open', hint: 'Space', disabled: !one, run: () => actions.open(one!) },
        { label: 'Open with default app', disabled: !one, run: () => actions.openExternal(one!) },
        ...apps.map((app): MenuItem => ({ label: `Open in ${app.name}`, run: () => actions.openWith(app, models) })),
        { label: 'Open with other app…', run: () => actions.openWithOther(models) },
        ...(apps.length > 0 ? [{ label: 'Edit app list…', run: actions.manageApps }] : []),
        { label: revealLabel, disabled: !one, run: () => actions.reveal(one!) },
        { label: models.length > 1 ? 'Copy paths' : 'Copy path', run: () => actions.copyPath(models) },
        'separator',
        {
          label: models.every((x) => x.favorite) ? 'Remove from favorites' : 'Add to favorites',
          hint: 'F',
          run: () => toggleFavorite(models),
        },
        { label: 'Edit tags…', hint: 'T', run: () => actions.tag(models) },
        {
          label: one?.archive ? 'Rename… (inside an archive)' : 'Rename…',
          hint: 'F2',
          disabled: !one || one.archive !== null,
          run: () => actions.rename(one!),
        },
        { label: 'Add guide images…', disabled: !one, run: () => actions.addModelImages(one!).catch(() => {}) },
        ...(one && one.images.length > 0
          ? [
              {
                label: `Remove ${one.images.length === 1 ? 'guide image' : `all ${one.images.length} guide images`}`,
                run: () => actions.removeModelImage(one).catch(() => {}),
              },
            ]
          : []),
        'separator',
        ...groupItems,
        'separator',
        archived
          ? { label: `Move to ${trashName} (inside an archive)`, disabled: true, run: () => {} }
          : { label: `Move${count} to ${trashName}`, hint: trashHint, danger: true, run: () => trash(models) },
      ],
    };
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
      actions.tag([...marked.values()]);
    } else if ((e.key === 'f' || e.key === 'F') && marked.size > 0 && !e.metaKey && !e.ctrlKey) {
      e.preventDefault();
      toggleFavorite([...marked.values()]);
    } else if ((e.key === 'g' || e.key === 'G') && (e.metaKey || e.ctrlKey) && marked.size > 0) {
      e.preventDefault();
      actions.group([...marked.values()]);
    } else if (e.key === 'F2' && marked.size === 1) {
      e.preventDefault();
      const [m] = marked.values();
      if (m.archive === null) actions.rename(m);
    } else if (isTrashKey(e) && marked.size > 0) {
      e.preventDefault();
      const models = [...marked.values()];
      if (models.every((m) => m.archive === null)) trash(models);
    }
  }

  /** "ZIP" for "packs/dragon.zip". */
  const archiveKind = (archive: string) => archive.split('.').pop()?.toUpperCase() ?? '';

  const folderOf = (m: ModelSummary) => m.relPath.split('/').slice(0, -1).join('/');

  function formatDims(d: [number, number, number]) {
    return d.map((v) => (v < 10 ? v.toFixed(1) : Math.round(v).toString())).join(' × ') + ' mm';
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
    <p class="empty">
      {filtering
        ? 'No models match.'
        : filter.favorites
          ? 'No favorites yet. Press F or right-click a model to add one.'
          : filter.duplicates
            ? 'No duplicates: every model on disk is unique.'
          : 'No models here yet.'}
    </p>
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
            class:grouped={m.group !== null}
            class:extra={!m.matched}
            class:sibling={m.group !== null && m.group.id === hoverGroup}
            class:stack={isStack(m)}
            style:--group={m.group ? groupColor(m.group.id) : null}
            title={m.relPath}
            onmouseenter={() => (hoverGroup = m.group?.id ?? null)}
            onmouseleave={() => (hoverGroup = null)}
            onclick={(e) => click(e, index, m)}
            ondblclick={() => open(index)}
            oncontextmenu={(e) => contextmenu(e, index, m)}
          >
            <div class="thumb">
              {#if m.hasThumb && m.hash}
                <img src={api.thumbUrl(m.hash)} alt="" draggable="false" decoding="async" />
              {:else if m.status === 'error'}
                <span class="problem" title={m.error ?? ''}>Can't read file</span>
              {:else}
                <span class="pending"></span>
              {/if}
              <span class="format" title={m.archive ? `Inside ${m.archive}` : undefined}
                >{m.format.toUpperCase()}{m.archive ? ` · ${archiveKind(m.archive)}` : ''}</span
              >
              {#if m.copies > 1}
                <span class="copies" title="{m.copies} identical files on disk">×{m.copies}</span>
              {/if}
              {#if m.group}
                {@const g = m.group}
                {#if filter.collapseGroups && g.inView > 1}
                  <!-- In collapsed mode the label opens and closes the group. -->
                  <span
                    class="group-label toggle"
                    role="button"
                    tabindex="-1"
                    title={expanded.has(g.id) ? 'Collapse group' : `Show all ${g.inView} parts`}
                    onclick={(e) => {
                      e.stopPropagation();
                      toggleExpanded(g);
                    }}
                    ondblclick={(e) => e.stopPropagation()}
                    onkeydown={() => {}}
                    >{expanded.has(g.id) ? '▾' : '▸'}
                    {g.name} · {expanded.has(g.id) ? `${g.index}/${g.size}` : `${g.inView} parts`}</span
                  >
                {:else}
                  <span class="group-label" title="Part {g.index} of {g.size} in “{g.name}”"
                    >{g.name} · {g.index}/{g.size}</span
                  >
                {/if}
              {/if}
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
              <span
                class="star"
                class:on={m.favorite}
                role="button"
                tabindex="-1"
                title={m.favorite ? 'Remove from favorites (F)' : 'Add to favorites (F)'}
                onclick={(e) => {
                  e.stopPropagation();
                  starCard(index, m);
                }}
                ondblclick={(e) => e.stopPropagation()}
                onkeydown={() => {}}>{m.favorite ? '★' : '☆'}</span
              >
            </div>
            <div class="name">{displayName(m.name)}</div>
            <div class="meta">
              {#if filter.duplicates}
                <!-- Copies share a name and size; where they are is what tells them apart. -->
                <span class="dims" title={m.relPath}>{folderOf(m) || '(top folder)'}</span>
              {:else}
                <span class="dims">{m.dims ? formatDims(m.dims) : ''}</span>
              {/if}
              <span class="bytes">{formatBytes(m.size)}</span>
            </div>
            <!-- Always present so every cell has the same height. -->
            <div class="tags"><TagChips tagIds={m.tagIds} {tagsById} max={3} /></div>
          </button>
        {:else}
          <div class="card placeholder"></div>
        {/if}
      </div>
    {/each}
  </div>
</div>

{#if menu}
  <ContextMenu {...menu} onclose={() => (menu = null)} />
{/if}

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
    height: 232px;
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

  /* Group parts: a bar in the group's color along the top edge. */
  .card.grouped {
    position: relative;
  }

  .card.grouped::before {
    content: '';
    position: absolute;
    top: -1px;
    left: 10px;
    right: 10px;
    height: 3px;
    border-radius: 0 0 3px 3px;
    background: var(--group);
  }

  .card.sibling:not(.selected) {
    border-color: var(--group);
  }

  /* Parts shown only because another part of the group matched. */
  .card.extra .thumb img {
    opacity: 0.45;
  }

  .card.extra .name {
    color: var(--muted);
  }

  /* A collapsed group: cards stacked behind the first part. */
  .card.stack {
    box-shadow:
      4px 4px 0 -1px var(--card),
      4px 4px 0 0 var(--group),
      8px 8px 0 -1px var(--card),
      8px 8px 0 0 var(--border);
  }

  .card.stack.selected {
    box-shadow:
      0 0 0 2px var(--accent-soft),
      4px 4px 0 -1px var(--card),
      4px 4px 0 0 var(--group),
      8px 8px 0 -1px var(--card),
      8px 8px 0 0 var(--border);
  }

  .group-label {
    position: absolute;
    left: 4px;
    bottom: 4px;
    /* Leaves room for the star. */
    max-width: calc(100% - 32px);
    padding: 1px 5px;
    border-radius: 3px;
    font-size: 10px;
    font-weight: 600;
    color: #fff;
    background: var(--group);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .group-label.toggle {
    cursor: pointer;
  }

  .group-label.toggle:hover {
    filter: brightness(1.1);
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

  .star {
    position: absolute;
    right: 4px;
    bottom: 4px;
    width: 20px;
    height: 18px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 3px;
    font-size: 13px;
    color: var(--muted);
    background: var(--card);
    visibility: hidden;
  }

  .star.on {
    color: var(--favorite);
    visibility: visible;
  }

  .card:hover .star,
  .card.selected .star {
    visibility: visible;
  }

  .star:hover {
    color: var(--favorite);
  }

  .tags {
    height: 16px;
    margin-top: 2px;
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

  .copies {
    position: absolute;
    top: 22px;
    right: 4px;
    padding: 1px 4px;
    border-radius: 3px;
    font-size: 9px;
    font-weight: 600;
    color: var(--card);
    background: var(--muted);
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
    display: flex;
    justify-content: space-between;
    gap: 6px;
    white-space: nowrap;
    color: var(--muted);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  .dims {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .bytes {
    flex: none;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
