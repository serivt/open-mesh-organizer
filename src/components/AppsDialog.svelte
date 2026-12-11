<script lang="ts">
  import type { App } from '../lib/types';

  interface Props {
    apps: App[];
    /** Asks for an app with the system picker and saves it. */
    onadd: () => Promise<void>;
    onremove: (app: App) => Promise<void>;
    onclose: () => void;
  }

  let { apps, onadd, onremove, onclose }: Props = $props();

  let dialog: HTMLDivElement;
  let error = $state<string | null>(null);

  $effect(() => dialog.focus());

  async function run(action: () => Promise<void>) {
    error = null;
    try {
      await action();
    } catch (e) {
      error = String(e);
    }
  }

  function onkeydown(e: KeyboardEvent) {
    // Keep keys away from the grid underneath.
    e.stopPropagation();
    if (e.key === 'Escape') onclose();
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose}>
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-label="Apps to open models with"
    tabindex="-1"
    bind:this={dialog}
    onclick={(e) => e.stopPropagation()}
    {onkeydown}
  >
    <header>Apps to open models with</header>
    {#if apps.length === 0}
      <p class="empty">No apps yet. Add your slicers to open models in them from the right-click menu.</p>
    {:else}
      <ul>
        {#each apps as app (app.id)}
          <li>
            <span class="name">{app.name}</span>
            <span class="path" title={app.path}>{app.path}</span>
            <button class="remove" title="Remove from the list" onclick={() => run(() => onremove(app))}>×</button>
          </li>
        {/each}
      </ul>
    {/if}
    {#if error}<p class="error">{error}</p>{/if}
    <div class="buttons">
      <button onclick={() => run(onadd)}>Add app…</button>
      <button class="primary" onclick={onclose}>Done</button>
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
    padding-top: 12vh;
    background: #0004;
  }

  .dialog {
    width: 440px;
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

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 50vh;
    overflow-y: auto;
  }

  li {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 4px 2px;
    border-bottom: 1px solid var(--border);
  }

  .name {
    flex: none;
    font-weight: 500;
  }

  .path {
    flex: 1;
    min-width: 0;
    color: var(--muted);
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .remove {
    border: none;
    padding: 0 6px;
    color: var(--muted);
  }

  .remove:hover {
    color: var(--danger);
  }

  .empty {
    margin: 0;
    color: var(--muted);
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
