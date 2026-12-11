<script lang="ts">
  import { onMount } from 'svelte';
  import * as api from './lib/api';
  import type { FolderNode, ModelSummary, Progress, Root, Selection } from './lib/types';
  import Sidebar from './components/Sidebar.svelte';
  import Grid from './components/Grid.svelte';

  let roots = $state.raw<Root[]>([]);
  let trees = $state.raw<Record<number, FolderNode>>({});
  let selection = $state<Selection>({ rootId: null, dir: null });
  let progress = $state.raw<Progress | null>(null);
  let error = $state<string | null>(null);
  let viewing = $state.raw<ModelSummary | null>(null);
  /** Bumped whenever the index changes, so the grid refetches. */
  let version = $state(0);

  async function loadRoots() {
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
      await loadRoots();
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
      await loadRoots();
      version++;
    });
  }

  onMount(() => {
    run(loadRoots);
    let refresh: ReturnType<typeof setTimeout> | undefined;
    const unlisten = [
      api.onProgress((p) => (progress = p.done < p.total ? p : null)),
      api.onModelsChanged(() => {
        version++;
        // Folder counts change far less often than thumbnails arrive.
        clearTimeout(refresh);
        refresh = setTimeout(() => run(loadRoots), 500);
      }),
    ];
    return () => {
      clearTimeout(refresh);
      unlisten.forEach((u) => u.then((f) => f()));
    };
  });
</script>

<div class="app">
  <header>
    <strong>Open Mesh Organizer</strong>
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

  <Sidebar {roots} {trees} {selection} onselect={(s) => (selection = s)} onadd={addFolder} onremove={removeFolder} />

  <main>
    {#if roots.length === 0}
      <div class="empty">
        <p>Pick a folder with STL or 3MF files. Nothing is copied or moved.</p>
        <button onclick={addFolder}>Add folder…</button>
      </div>
    {:else}
      <Grid {selection} {version} active={viewing === null} onopen={(m) => (viewing = m)} />
    {/if}
  </main>
</div>

{#if viewing}
  <!-- Loaded on first use: three.js is most of the bundle and startup should be instant. -->
  {#await import('./components/Viewer.svelte') then { default: Viewer }}
    <Viewer model={viewing} onclose={() => (viewing = null)} />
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
    min-width: 0;
    min-height: 0;
  }

  .empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    color: var(--muted);
  }
</style>
