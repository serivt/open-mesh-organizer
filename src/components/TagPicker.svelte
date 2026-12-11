<script lang="ts">
  import { untrack } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import { tagColor } from '../lib/tags';
  import type { Tag, TagTarget } from '../lib/types';

  interface Props {
    targets: TagTarget[];
    /** What is being tagged, e.g. a model name or "40 models in Toys". */
    label: string;
    tags: Tag[];
    onchange: (fileIds: number[], add: number[], remove: number[]) => Promise<void>;
    oncreate: (name: string) => Promise<Tag>;
    onclose: () => void;
    /** Offered when the models have group parts that are not included yet. */
    expand?: { label: string; run: () => void };
  }

  let { targets, label, tags, onchange, oncreate, onclose, expand }: Props = $props();

  // Snapshot of the targets when the picker opened; edits are tracked locally.
  const initial = untrack(() => targets);
  const fileIds = initial.map((m) => m.id);
  /** Tag id → how many of the models carry it; updated optimistically. */
  const assigned = new SvelteMap<number, number>();
  for (const m of initial) for (const t of m.tagIds) assigned.set(t, (assigned.get(t) ?? 0) + 1);

  let query = $state('');
  let input: HTMLInputElement;

  const shown = $derived(tags.filter((t) => t.name.toLowerCase().includes(query.trim().toLowerCase())));
  const exact = $derived(tags.find((t) => t.name.toLowerCase() === query.trim().toLowerCase()));

  const coverage = (id: number) => {
    const n = assigned.get(id) ?? 0;
    return n === 0 ? 'none' : n === initial.length ? 'all' : 'some';
  };

  async function toggle(id: number) {
    // Mixed or unassigned: assign to all. Assigned to all: remove from all.
    if (coverage(id) === 'all') {
      assigned.delete(id);
      await onchange(fileIds, [], [id]);
    } else {
      assigned.set(id, initial.length);
      await onchange(fileIds, [id], []);
    }
  }

  async function submit() {
    const name = query.trim();
    if (!name) return;
    if (exact) {
      if (coverage(exact.id) !== 'all') await toggle(exact.id);
    } else {
      const tag = await oncreate(name);
      assigned.set(tag.id, initial.length);
      await onchange(fileIds, [tag.id], []);
    }
    query = '';
  }

  function onkeydown(e: KeyboardEvent) {
    // Keep keys away from the grid underneath.
    e.stopPropagation();
    if (e.key === 'Escape') onclose();
    else if (e.key === 'Enter') submit();
  }

  $effect(() => input.focus());
</script>

<div class="backdrop" role="presentation" onclick={onclose}>
  <div
    class="picker"
    role="dialog"
    aria-modal="true"
    aria-label="Tags"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    {onkeydown}
  >
    <header>
      Tags for {label}
    </header>
    {#if expand}
      <button class="expand" onclick={expand.run}>+ {expand.label}</button>
    {/if}
    <input bind:this={input} bind:value={query} placeholder="Filter or create a tag…" />
    <ul>
      {#each shown as tag (tag.id)}
        {@const s = coverage(tag.id)}
        <li>
          <label>
            <input
              type="checkbox"
              checked={s === 'all'}
              indeterminate={s === 'some'}
              onchange={() => toggle(tag.id)}
            />
            <span class="dot" style:background={tagColor(tag.id)}></span>
            <span class="name">{tag.name}</span>
          </label>
        </li>
      {/each}
      {#if query.trim() && !exact}
        <li>
          <button class="create" onclick={submit}>Create “{query.trim()}”</button>
        </li>
      {/if}
    </ul>
    <footer>Enter adds or creates · Esc closes</footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding-top: 12vh;
    background: #0004;
  }

  .picker {
    width: 320px;
    max-height: 60vh;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--card);
    box-shadow: 0 12px 40px #0005;
    overflow: hidden;
    outline: none;
  }

  header {
    padding: 10px 12px 6px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  input:not([type]) {
    margin: 0 12px 8px;
    padding: 6px 8px;
    font: inherit;
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    outline: none;
  }

  input:not([type]):focus {
    border-color: var(--accent);
  }

  ul {
    flex: 1;
    margin: 0;
    padding: 0 6px;
    list-style: none;
    overflow-y: auto;
  }

  label,
  .create {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 5px 6px;
    border-radius: 5px;
    cursor: pointer;
  }

  label:hover {
    background: var(--accent-soft);
  }

  .expand {
    margin: 0 12px 8px;
    padding: 0;
    border: none;
    color: var(--accent);
    font-size: 12px;
    text-align: left;
  }

  .create {
    border: none;
    color: var(--accent);
    text-align: left;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
  }

  .name {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  footer {
    padding: 8px 12px;
    color: var(--muted);
    font-size: 11px;
    border-top: 1px solid var(--border);
  }
</style>
