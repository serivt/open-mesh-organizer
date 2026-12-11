<script lang="ts">
  import { untrack } from 'svelte';
  import type { GroupSuggestion } from '../lib/types';

  interface Props {
    /** Folder the suggestions were made for. */
    folder: string;
    suggestions: GroupSuggestion[];
    /** Creates the chosen groups; rejects with a message on failure. */
    oncreate: (groups: GroupSuggestion[]) => Promise<void>;
    onclose: () => void;
  }

  let { folder, suggestions, oncreate, onclose }: Props = $props();

  // Editable copies of the suggestions as opened; every one starts selected.
  let rows = $state(untrack(() => suggestions.map((s) => ({ ...s, chosen: true }))));
  let error = $state<string | null>(null);
  let busy = $state(false);

  const chosen = $derived(rows.filter((r) => r.chosen && r.name.trim()));

  async function submit() {
    if (busy || chosen.length === 0) return;
    busy = true;
    error = null;
    try {
      await oncreate(chosen.map(({ chosen: _, ...s }) => ({ ...s, name: s.name.trim() })));
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    e.stopPropagation();
    if (e.key === 'Escape') onclose();
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose}>
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-label="Suggested groups"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    {onkeydown}
  >
    <header>Suggested groups in {folder}</header>
    {#if rows.length === 0}
      <p class="empty">
        No ungrouped models here share the start of their name (like <code>dragon_head</code> and
        <code>dragon_wing</code>). You can still select models and press Group.
      </p>
    {:else}
      <p class="hint">Models in the same folder whose names start the same. Uncheck or rename before creating.</p>
      <ul>
        {#each rows as row, i (i)}
          <li>
            <input type="checkbox" bind:checked={row.chosen} aria-label="Create this group" />
            <div class="body">
              <input class="name" bind:value={row.name} spellcheck="false" disabled={!row.chosen} />
              <span class="parts" title={row.names.join('\n')}>
                {row.names.length} parts{row.dir ? ` in ${row.dir}` : ''}: {row.names.join(', ')}
              </span>
            </div>
          </li>
        {/each}
      </ul>
    {/if}
    {#if error}<p class="error">{error}</p>{/if}
    <div class="buttons">
      <button onclick={onclose}>{rows.length === 0 ? 'Close' : 'Cancel'}</button>
      {#if rows.length > 0}
        <button class="primary" onclick={submit} disabled={busy || chosen.length === 0}>
          Create {chosen.length} group{chosen.length === 1 ? '' : 's'}
        </button>
      {/if}
    </div>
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
    padding-top: 10vh;
    background: #0004;
  }

  .dialog {
    width: 480px;
    max-height: 75vh;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--card);
    box-shadow: 0 12px 40px #0005;
    outline: none;
  }

  header {
    font-weight: 600;
  }

  .hint,
  .empty {
    margin: 0;
    color: var(--muted);
    font-size: 12px;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
  }

  li {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 6px 0;
    border-top: 1px solid var(--border);
  }

  li > input {
    margin-top: 6px;
  }

  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .name {
    padding: 4px 6px;
    font: inherit;
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 5px;
    outline: none;
  }

  .name:focus {
    border-color: var(--accent);
  }

  .parts {
    color: var(--muted);
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .error {
    margin: 0;
    color: var(--danger);
    font-size: 12px;
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .primary {
    border-color: var(--accent);
    color: var(--accent);
  }
</style>
