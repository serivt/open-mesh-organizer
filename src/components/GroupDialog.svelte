<script lang="ts">
  import { groupColor } from '../lib/groups';
  import type { Group } from '../lib/types';

  interface Props {
    /** What is being grouped, e.g. "3 models" or "12 models in Dragon". */
    label: string;
    /** How many models; a new group needs at least two. */
    count: number;
    suggested: string;
    groups: Group[];
    oncreate: (name: string) => Promise<void>;
    onadd: (group: Group) => Promise<void>;
    onclose: () => void;
  }

  let { label, count, suggested, groups, oncreate, onadd, onclose }: Props = $props();

  let input: HTMLInputElement;
  let query = $state('');
  /** The suggestion fills the box; the list is only narrowed once the user types. */
  let typed = $state(false);
  let error = $state<string | null>(null);
  let busy = $state(false);

  const canCreate = $derived(count >= 2);
  const shown = $derived(
    typed ? groups.filter((g) => g.name.toLowerCase().includes(query.trim().toLowerCase())) : groups,
  );

  $effect(() => {
    input.value = suggested;
    query = suggested;
    input.focus();
    input.select();
  });

  async function act(action: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = null;
    try {
      await action();
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function submit() {
    if (canCreate && query.trim()) act(() => oncreate(query.trim()));
    else if (shown.length > 0) act(() => onadd(shown[0]));
  }

  function onkeydown(e: KeyboardEvent) {
    // Keep keys away from the grid underneath.
    e.stopPropagation();
    if (e.key === 'Escape') onclose();
    else if (e.key === 'Enter') submit();
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose}>
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-label="Group"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    {onkeydown}
  >
    <header>Group {label}</header>
    <input
      bind:this={input}
      placeholder={canCreate ? 'New group name, or filter groups…' : 'Filter groups…'}
      spellcheck="false"
      oninput={(e) => {
        query = e.currentTarget.value;
        typed = true;
      }}
    />
    {#if error}<p class="error">{error}</p>{/if}
    <ul>
      {#if canCreate && query.trim()}
        <li>
          <button class="create" onclick={() => act(() => oncreate(query.trim()))}>
            New group “{query.trim()}”
          </button>
        </li>
      {/if}
      {#if shown.length > 0}
        <li class="caption">Add to an existing group</li>
      {/if}
      {#each shown as group (group.id)}
        <li>
          <button class="row" onclick={() => act(() => onadd(group))}>
            <span class="dot" style:background={groupColor(group.id)}></span>
            <span class="name">{group.name}</span>
            <span class="count">{group.count} parts</span>
          </button>
        </li>
      {/each}
      {#if !canCreate && groups.length === 0}
        <li class="caption">No groups yet. Select two or more models to make one.</li>
      {/if}
    </ul>
    <footer>Enter {canCreate ? 'creates the group' : 'adds to the first group'} · Esc closes</footer>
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

  .dialog {
    width: 340px;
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

  input {
    margin: 0 12px 8px;
    padding: 6px 8px;
    font: inherit;
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    outline: none;
  }

  input:focus {
    border-color: var(--accent);
  }

  .error {
    margin: 0 12px 8px;
    color: var(--danger);
    font-size: 12px;
  }

  ul {
    flex: 1;
    margin: 0;
    padding: 0 6px 6px;
    list-style: none;
    overflow-y: auto;
  }

  .caption {
    padding: 6px 6px 2px;
    color: var(--muted);
    font-size: 11px;
  }

  .row,
  .create {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 5px 6px;
    border: none;
    border-radius: 5px;
    text-align: left;
  }

  .create {
    color: var(--accent);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 2px;
    flex: none;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .count {
    color: var(--muted);
    font-size: 11px;
  }

  footer {
    padding: 6px 12px 8px;
    border-top: 1px solid var(--border);
    color: var(--muted);
    font-size: 11px;
  }
</style>
