<script lang="ts">
  import { onMount } from 'svelte';
  import * as api from './lib/api';
  import { displayName } from './lib/format';
  import { suggestGroupName } from './lib/groups';
  import { absolutePath, trashName } from './lib/platform';
  import type {
    App,
    DuplicateStats,
    Filter,
    FolderNode,
    FormatCount,
    Group,
    GroupEdit,
    GroupInfo,
    GroupSuggestion,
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
  import GroupDialog from './components/GroupDialog.svelte';
  import SuggestDialog from './components/SuggestDialog.svelte';
  import AppsDialog from './components/AppsDialog.svelte';

  let roots = $state.raw<Root[]>([]);
  let trees = $state.raw<Record<number, FolderNode>>({});
  let selection = $state<Selection>({ rootId: null, dir: null });
  let progress = $state.raw<Progress | null>(null);
  let error = $state<string | null>(null);
  let viewing = $state.raw<ModelSummary | null>(null);
  let tagging = $state.raw<TagEdit | null>(null);
  let renaming = $state.raw<ModelSummary | null>(null);
  let grouping = $state.raw<GroupEdit | null>(null);
  let groups = $state.raw<Group[]>([]);
  let renamingGroup = $state.raw<GroupInfo | null>(null);
  let apps = $state.raw<App[]>([]);
  let managingApps = $state(false);
  let suggesting = $state.raw<{ folder: string; suggestions: GroupSuggestion[] } | null>(null);
  /** A dialog or the viewer owns the keyboard. */
  const busy = $derived(
    [viewing, tagging, renaming, grouping, renamingGroup, suggesting].some((open) => open !== null) || managingApps,
  );
  let tags = $state.raw<Tag[]>([]);
  let tagFilter = $state.raw<number[]>([]);
  let favoriteCount = $state(0);
  let duplicates = $state.raw<DuplicateStats>({ count: 0, wasted: 0 });
  let formats = $state.raw<FormatCount[]>([]);
  let formatFilter = $state.raw<ModelFormat[]>([]);
  /** What the search box shows; `searchText` follows it after a short pause. */
  let searchInput = $state('');
  let searchText = $state('');
  let searchBox: HTMLInputElement;

  interface ViewOptions {
    sort: SortKey;
    descending: boolean;
    collapseGroups: boolean;
  }

  /** Order and stacking are remembered on this machine; storage may be unavailable. */
  const VIEW_KEY = 'omo.view';
  let view = $state.raw<ViewOptions>(loadView());

  function loadView(): ViewOptions {
    try {
      const saved = JSON.parse(localStorage.getItem(VIEW_KEY) ?? 'null');
      if (['name', 'size', 'modified'].includes(saved?.sort)) {
        return {
          sort: saved.sort,
          descending: saved.descending === true,
          collapseGroups: saved.collapseGroups === true,
        };
      }
    } catch {
      // Fall through to the default.
    }
    return { sort: 'name', descending: false, collapseGroups: false };
  }

  function setView(change: Partial<ViewOptions>) {
    view = { ...view, ...change };
    try {
      localStorage.setItem(VIEW_KEY, JSON.stringify(view));
    } catch {
      // Not remembered, still applied.
    }
  }

  const filter: Filter = $derived({
    ...selection,
    ...view,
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
    favoriteCount = await api.favoriteCount();
    duplicates = await api.duplicateStats();
    apps = await api.listApps();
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
    const label = models.length === 1 ? displayName(models[0].name) : `${models.length} models`;
    // Offer the rest of any group only some of whose parts are selected.
    const partial = new Map<number, GroupInfo>();
    for (const m of models) {
      const g = m.group;
      if (g && models.filter((x) => x.group?.id === g.id).length < g.size) partial.set(g.id, g);
    }
    const ids = [...partial.keys()];
    const expand =
      ids.length === 0
        ? undefined
        : {
            label:
              ids.length === 1
                ? `Include all ${partial.get(ids[0])!.size} parts of “${partial.get(ids[0])!.name}”`
                : `Include all parts of ${ids.length} groups`,
            run: () =>
              run(async () => {
                const parts = await api.groupTagTargets(ids);
                const targets = new Map<number, { id: number; tagIds: number[] }>();
                for (const t of [...models, ...parts]) targets.set(t.id, t);
                tagging = { targets: [...targets.values()], label: `${targets.size} models` };
              }),
          };
    tagging = { targets: models, label, expand };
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

  /** Folder a model is in, for naming a new group. */
  const folderName = (m: ModelSummary) => m.relPath.split('/').slice(-2, -1)[0] ?? '';

  async function openGroupDialog(edit: GroupEdit) {
    await run(async () => {
      groups = await api.listGroups();
      grouping = edit;
    });
  }

  function groupModels(models: ModelSummary[]) {
    openGroupDialog({
      fileIds: models.map((m) => m.id),
      label: models.length === 1 ? displayName(models[0].name) : `${models.length} models`,
      suggested: suggestGroupName(
        models.map((m) => m.name),
        folderName(models[0]),
      ),
    });
  }

  async function groupFolder(rootId: number, dir: string, name: string) {
    await run(async () => {
      const targets = await api.folderTagTargets(rootId, dir);
      if (targets.length < 2) return;
      await openGroupDialog({
        fileIds: targets.map((t) => t.id),
        label: `${targets.length} models in ${name}`,
        suggested: name,
      });
    });
  }

  async function suggestGroups(rootId: number, dir: string, name: string) {
    await run(async () => {
      suggesting = { folder: name, suggestions: await api.groupSuggestions(rootId, dir) };
    });
  }

  async function dissolveGroup(group: GroupInfo) {
    const ok = await api.confirmAction(
      `Ungroup “${group.name}”?\n\nIts ${group.size} models stay where they are; only the group is removed.`,
      'Ungroup',
      'Ungroup',
    );
    if (ok) await mutate(() => api.deleteGroup(group.id)).catch(() => {});
  }

  /** Where to start picking pictures: reference pictures usually sit next to the models. */
  function folderOf(model: ModelSummary) {
    const root = roots.find((r) => r.id === model.rootId);
    // A model inside an archive starts next to the archive.
    const rel = model.archive ?? model.relPath;
    return root ? absolutePath(root.path, rel.split('/').slice(0, -1).join('/')) : undefined;
  }

  async function addGroupImages(group: GroupInfo, near: ModelSummary) {
    await run(async () => {
      const paths = await api.pickImages(folderOf(near));
      if (paths.length === 0) return;
      await api.addGroupImages(group.id, paths);
      version++;
    });
  }

  async function addModelImages(model: ModelSummary) {
    const paths = await api.pickImages(folderOf(model));
    if (paths.length === 0) return [];
    return mutate(() => api.addModelImages(model.id, paths));
  }

  const modelActions: ModelActions = {
    open: (m) => (viewing = m),
    openExternal: (m) => run(() => api.openModel(m.id)),
    openWith: (app, models) => run(() => api.openWith(app.id, models.map((m) => m.id))),
    openWithOther: (models) =>
      run(async () => {
        const app = await api.addApp();
        if (!app) return;
        apps = await api.listApps();
        await api.openWith(app.id, models.map((m) => m.id));
      }),
    manageApps: () => (managingApps = true),
    reveal: (m) => run(() => api.revealModel(m.id)),
    copyPath: copyPaths,
    tag: tagModels,
    rename: (m) => (renaming = m),
    trash: trashModels,
    group: groupModels,
    removeFromGroup: (models) => mutate(() => api.removeFromGroup(models.map((m) => m.id))).catch(() => {}),
    setFavorite: (models, favorite) =>
      mutate(() => api.setFavorite(models.map((m) => m.id), favorite)).catch(() => {}),
    renameGroup: (g) => (renamingGroup = g),
    dissolveGroup,
    addGroupImages,
    removeGroupImage: (g, name) => mutate(() => api.removeGroupImage(g.id, name)).catch(() => {}),
    addModelImages,
    removeModelImage: (m, name) => mutate(() => api.removeModelImage(m.id, name)),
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
    if (busy) return;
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
    {favoriteCount}
    {duplicates}
    onselect={(s) => (selection = s)}
    onadd={addFolder}
    onremove={removeFolder}
    ontag={tagFolder}
    onreveal={(rootId, dir) => run(() => api.revealFolder(rootId, dir))}
    onrescan={(rootId) => run(() => api.rescanRoot(rootId))}
    ongroup={groupFolder}
    onsuggest={suggestGroups}
  >
    <FormatList {formats} active={formatFilter} ontoggle={toggleFormatFilter} />
    {#snippet bottom()}
      <TagList
        {tags}
        active={tagFilter}
        ontoggle={toggleTagFilter}
        oncreate={(name) => mutate(() => api.createTag(name)).catch(() => {})}
        onrename={(id, name) => mutate(() => api.renameTag(id, name)).catch(() => {})}
        ondelete={deleteTag}
      />
    {/snippet}
  </Sidebar>

  <main>
    {#if roots.length === 0}
      <div class="empty">
        <p>
          Pick a folder with STL, 3MF, OBJ, ChiTuBox (.ctp) or Blender (.blend) files, loose or in .zip, .7z or .rar archives. Nothing is
          copied or moved.
        </p>
        <button onclick={addFolder}>Add folder…</button>
      </div>
    {:else}
      <SortBar
        fixedOrder={selection.duplicates ? 'Copies together, largest first' : null}
        sort={view.sort}
        descending={view.descending}
        onchange={(sort, descending) => setView({ sort, descending })}
        collapse={view.collapseGroups}
        oncollapse={(collapseGroups) => setView({ collapseGroups })}
      />
      <Grid {filter} {tags} {apps} {version} active={!busy} actions={modelActions} />
    {/if}
  </main>
</div>

{#if tagging}
  <!-- Including the rest of a group replaces the targets: start the picker afresh. -->
  {#key tagging}
    <TagPicker
      targets={tagging.targets}
      label={tagging.label}
      expand={tagging.expand}
      {tags}
      onchange={(fileIds, add, remove) => mutate(() => api.setTags(fileIds, add, remove))}
      oncreate={(name) => mutate(() => api.createTag(name))}
      onclose={() => (tagging = null)}
    />
  {/key}
{/if}

{#if grouping}
  {@const edit = grouping}
  <GroupDialog
    label={edit.label}
    count={edit.fileIds.length}
    suggested={edit.suggested}
    {groups}
    oncreate={async (name) => {
      // Errors stay in the dialog.
      await api.createGroup(name, edit.fileIds);
      version++;
    }}
    onadd={async (group) => {
      await api.addToGroup(group.id, edit.fileIds);
      version++;
    }}
    onclose={() => (grouping = null)}
  />
{/if}

{#if renamingGroup}
  {@const group = renamingGroup}
  <RenameDialog
    name={group.name}
    title="Rename group"
    keepExtension={false}
    onsubmit={async (name) => {
      await api.renameGroup(group.id, name);
      version++;
    }}
    onclose={() => (renamingGroup = null)}
  />
{/if}

{#if suggesting}
  <SuggestDialog
    folder={suggesting.folder}
    suggestions={suggesting.suggestions}
    oncreate={async (chosen) => {
      try {
        for (const s of chosen) await api.createGroup(s.name, s.fileIds);
      } finally {
        version++;
      }
    }}
    onclose={() => (suggesting = null)}
  />
{/if}

{#if managingApps}
  <AppsDialog
    {apps}
    onadd={async () => {
      if (await api.addApp()) apps = await api.listApps();
    }}
    onremove={async (app) => {
      await api.removeApp(app.id);
      apps = await api.listApps();
    }}
    onclose={() => (managingApps = false)}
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
    <Viewer
      model={viewing}
      {tags}
      onaddimages={modelActions.addGroupImages}
      onremoveimage={modelActions.removeGroupImage}
      onaddmodelimages={modelActions.addModelImages}
      onremovemodelimage={modelActions.removeModelImage}
      onclose={() => (viewing = null)}
    />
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
