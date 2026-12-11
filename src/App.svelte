<script lang="ts">
  import { onMount } from 'svelte';
  import * as api from './lib/api';
  import { displayName } from './lib/format';
  import { absolutePath, trashName } from './lib/platform';
  import type {
    Filter,
    FolderNode,
    FormatCount,
    ModelFormat,
    ModelActions,
    ModelSummary,
    Progress,
    Root,
    Selection,
    SortKey,
    Tag,
    TagEdit,
  } from './lib/types';
  import Sidebar from './components/Sidebar.svelte';
  import Grid from './components/Grid.svelte';
  import FormatList from './components/FormatList.svelte';
  import SortBar from './components/SortBar.svelte';
  import TagList from './components/TagList.svelte';
  import TagPicker from './components/TagPicker.svelte';
  import RenameDialog from './components/RenameDialog.svelte';

  let roots = $state.raw<Root[]>([]);
  let trees = $state.raw<Record<number, FolderNode>>({});
  let selection = $state<Selection>({ rootId: null, dir: null });
  let progress = $state.raw<Progress | null>(null);
  let error = $state<string | null>(null);
  let viewing = $state.raw<ModelSummary | null>(null);
  let tagging = $state.raw<TagEdit | null>(null);
  let renaming = $state.raw<ModelSummary | null>(null);
  let tags = $state.raw<Tag[]>([]);
  let tagFilter = $state.raw<number[]>([]);
  let formats = $state.raw<FormatCount[]>([]);
  let formatFilter = $state.raw<ModelFormat[]>([]);
  /** What the search box shows; `searchText` follows it after a short pause. */
  let searchInput = $state('');
  let searchText = $state('');
  let searchBox: HTMLInputElement;

  /** The chosen order is remembered on this machine; storage may be unavailable. */
  const SORT_KEY = 'omo.sort';
  let order = $state.raw<{ sort: SortKey; descending: boolean }>(loadOrder());

  function loadOrder(): { sort: SortKey; descending: boolean } {
    try {
      const saved = JSON.parse(localStorage.getItem(SORT_KEY) ?? 'null');
      if (['name', 'size', 'modified'].includes(saved?.sort)) {
        return { sort: saved.sort, descending: saved.descending === true };
      }
    } catch {
      // Fall through to the default.
    }
    return { sort: 'name', descending: false };
  }

  function setOrder(sort: SortKey, descending: boolean) {
    order = { sort, descending };
    try {
      localStorage.setItem(SORT_KEY, JSON.stringify(order));
    } catch {
      // Not remembered, still applied.
    }
  }

  const filter: Filter = $derived({
    ...selection,
    ...order,
    text: searchText,
    tagIds: tagFilter,
    formats: formatFilter,
  });

  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const text = searchInput;
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => (searchText = text), 150);
  });
  /** Bumped whenever the index changes, so the grid refetches. */
  let version = $state(0);

  async function loadSidebar() {
    tags = await api.listTags();
    // A deleted tag can no longer filter.
    if (tagFilter.some((id) => !tags.some((t) => t.id === id))) {
      tagFilter = tagFilter.filter((id) => tags.some((t) => t.id === id));
    }
    formats = await api.formatCounts();
    roots = await api.listRoots();
    const entries = await Promise.all(roots.map(async (r) => [r.id, await api.folderTree(r.id)] as const));
    trees = Object.fromEntries(entries);
  }

  async function run(action: () => Promise<unknown>) {
    try {
      error = null;
      await action();
    } catch (e) {
      error = String(e);
    }
  }

  async function addFolder() {
    await run(async () => {
      const path = await api.pickFolder();
      if (!path) return;
      const root = await api.addRoot(path);
      await loadSidebar();
      selection = { rootId: root.id, dir: null };
    });
  }

  async function removeFolder(root: Root) {
    await run(async () => {
      const ok = await api.confirmAction(
        `Stop showing ${root.path}?\n\nFiles on disk are not touched, but tags for these models are forgotten.`,
        'Remove folder',
      );
      if (!ok) return;
      await api.removeRoot(root.id);
      if (selection.rootId === root.id) selection = { rootId: null, dir: null };
      await loadSidebar();
      version++;
    });
  }

  /** Runs a change to tags or files, then refreshes counts and the grid. */
  async function mutate<T>(action: () => Promise<T>): Promise<T> {
    try {
      error = null;
      return await action();
    } catch (e) {
      error = String(e);
      throw e;
    } finally {
      version++;
      loadSidebar().catch((e) => (error = String(e)));
    }
  }

  async function deleteTag(tag: Tag) {
    const ok = await api.confirmAction(
      `Delete the tag "${tag.name}"?\n\nIt is removed from ${tag.count} model${tag.count === 1 ? '' : 's'}.`,
      'Delete tag',
      'Delete',
    );
    if (ok) await mutate(() => api.deleteTag(tag.id)).catch(() => {});
  }

  function tagModels(models: ModelSummary[]) {
    tagging = { targets: models, label: models.length === 1 ? displayName(models[0].name) : `${models.length} models` };
  }

  async function tagFolder(rootId: number, dir: string, name: string) {
    await run(async () => {
      const targets = await api.folderTagTargets(rootId, dir);
      if (targets.length === 0) return;
      tagging = { targets, label: `${targets.length} model${targets.length === 1 ? '' : 's'} in ${name}` };
    });
  }

  async function trashModels(models: ModelSummary[]): Promise<boolean> {
    const what = models.length === 1 ? `"${models[0].name}"` : `${models.length} models`;
    const ok = await api.confirmAction(
      `Move ${what} to the ${trashName}?\n\nYou can restore ${models.length === 1 ? 'it' : 'them'} from the ${trashName}; tags come back with ${models.length === 1 ? 'it' : 'them'}.`,
      `Move to ${trashName}`,
      `Move to ${trashName}`,
    );
    if (!ok) return false;
    await mutate(() => api.trashModels(models.map((m) => m.id))).catch(() => {});
    return true;
  }

  function copyPaths(models: ModelSummary[]) {
    const paths = models.flatMap((m) => {
      const root = roots.find((r) => r.id === m.rootId);
      return root ? [absolutePath(root.path, m.relPath)] : [];
    });
    run(() => api.copyText(paths.join('\n')));
  }

  const modelActions: ModelActions = {
    open: (m) => (viewing = m),
    openExternal: (m) => run(() => api.openModel(m.id)),
    reveal: (m) => run(() => api.revealModel(m.id)),
    copyPath: copyPaths,
    tag: tagModels,
    rename: (m) => (renaming = m),
    trash: trashModels,
  };

  function toggleFormatFilter(format: ModelFormat) {
    formatFilter = formatFilter.includes(format)
      ? formatFilter.filter((f) => f !== format)
      : [...formatFilter, format];
  }

  function toggleTagFilter(id: number) {
    tagFilter = tagFilter.includes(id) ? tagFilter.filter((t) => t !== id) : [...tagFilter, id];
  }

  function onkeydown(e: KeyboardEvent) {
    if (viewing || tagging || renaming) return;
    const inSearch = e.target === searchBox;
    if ((e.key === 'f' && (e.metaKey || e.ctrlKey)) || (e.key === '/' && !inSearch)) {
      e.preventDefault();
      searchBox.focus();
      searchBox.select();
    } else if (e.key === 'Escape' && inSearch) {
      searchInput = '';
      searchText = '';
      searchBox.blur();
    } else if (e.key === 'Enter' && inSearch) {
      // Leave the box so the arrow keys move through the results.
      searchBox.blur();
    }
  }

  onMount(() => {
    run(loadSidebar);
    let refresh: ReturnType<typeof setTimeout> | undefined;
    const unlisten = [
      api.onProgress((p) => (progress = p.done < p.total ? p : null)),
      api.onModelsChanged(() => {
        version++;
        // Folder counts change far less often than thumbnails arrive.
        clearTimeout(refresh);
        refresh = setTimeout(() => run(loadSidebar), 500);
      }),
    ];
    return () => {
      clearTimeout(refresh);
      unlisten.forEach((u) => u.then((f) => f()));
    };
  });
</script>

<!-- The webview's own menu (Reload, Inspect…) is only useful in text fields. -->
<svelte:window
  {onkeydown}
  oncontextmenu={(e) => {
    if (!(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)) e.preventDefault();
  }}
/>

<div class="app">
  <header>
    <strong>Open Mesh Organizer</strong>
    <input
      class="search"
      type="search"
      placeholder="Search names, folders and tags  ( / )"
      bind:this={searchBox}
      bind:value={searchInput}
      disabled={roots.length === 0}
    />
    <div class="status">
      {#if error}
        <span class="error" title={error}>{error}</span>
      {:else if progress}
        <span>Indexing {progress.done.toLocaleString()} / {progress.total.toLocaleString()}</span>
        <progress max={progress.total} value={progress.done}></progress>
      {/if}
    </div>
    <button onclick={() => run(api.rescan)} disabled={roots.length === 0}>Rescan</button>
  </header>

  <Sidebar
    {roots}
    {trees}
    {selection}
    onselect={(s) => (selection = s)}
    onadd={addFolder}
    onremove={removeFolder}
    ontag={tagFolder}
    onreveal={(rootId, dir) => run(() => api.revealFolder(rootId, dir))}
    onrescan={(rootId) => run(() => api.rescanRoot(rootId))}
  >
    <FormatList {formats} active={formatFilter} ontoggle={toggleFormatFilter} />
    <TagList
      {tags}
      active={tagFilter}
      ontoggle={toggleTagFilter}
      oncreate={(name) => mutate(() => api.createTag(name)).catch(() => {})}
      onrename={(id, name) => mutate(() => api.renameTag(id, name)).catch(() => {})}
      ondelete={deleteTag}
    />
  </Sidebar>

  <main>
    {#if roots.length === 0}
      <div class="empty">
        <p>Pick a folder with STL, 3MF or OBJ files. Nothing is copied or moved.</p>
        <button onclick={addFolder}>Add folder…</button>
      </div>
    {:else}
      <SortBar sort={order.sort} descending={order.descending} onchange={setOrder} />
      <Grid
        {filter}
        {tags}
        {version}
        active={viewing === null && tagging === null && renaming === null}
        actions={modelActions}
      />
    {/if}
  </main>
</div>

{#if tagging}
  <TagPicker
    targets={tagging.targets}
    label={tagging.label}
    {tags}
    onchange={(fileIds, add, remove) => mutate(() => api.setTags(fileIds, add, remove))}
    oncreate={(name) => mutate(() => api.createTag(name))}
    onclose={() => (tagging = null)}
  />
{/if}

{#if renaming}
  <RenameDialog
    name={renaming.name}
    onsubmit={async (name) => {
      // Errors stay in the dialog so the name can be fixed.
      await api.renameModel(renaming!.id, name);
      version++;
    }}
    onclose={() => (renaming = null)}
  />
{/if}

{#if viewing}
  <!-- Loaded on first use: three.js is most of the bundle and startup should be instant. -->
  {#await import('./components/Viewer.svelte') then { default: Viewer }}
    <Viewer model={viewing} {tags} onclose={() => (viewing = null)} />
  {/await}
{/if}

<style>
  .app {
    display: grid;
    grid-template-columns: 240px 1fr;
    grid-template-rows: 44px 1fr;
    height: 100%;
  }

  header {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 0 14px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }

  .search {
    width: min(420px, 40%);
    padding: 5px 10px;
    font: inherit;
    color: var(--text);
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 6px;
    outline: none;
  }

  .search:focus {
    border-color: var(--accent);
  }

  .status {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--muted);
    min-width: 0;
  }

  .status progress {
    width: 160px;
    height: 6px;
  }

  .error {
    color: var(--danger);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  main {
    display: grid;
    grid-template-rows: 34px minmax(0, 1fr);
    min-width: 0;
    min-height: 0;
  }

  .empty {
    grid-row: 1 / -1;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    color: var(--muted);
  }
</style>
