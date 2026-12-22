<script lang="ts">
  // Asks before the viewer's changes are written: over the model, or as a copy
  // picked in the system's save dialog (which opens in the model's folder). With
  // cuts, the pieces can be written instead: in one file, or one file each.
  import type { SavedModel, SavedParts } from '../lib/types';

  interface Props {
    /** File name of the model. */
    name: string;
    /** The changes that will be made, one line each; empty when there are none. */
    changes: string[];
    /** Why it cannot be saved over (an archive, a format the app cannot write), if so. */
    overReason: string | null;
    /** Resolves to what was saved, null when the save dialog was cancelled; rejects with a message. */
    onsave: (copy: boolean) => Promise<SavedModel | null>;
    /** Cuts of the Cut mode; with any, the pieces can be saved instead. */
    cuts: number;
    /** Resolves to the pieces saved, null when the dialog was cancelled; rejects with a message. */
    onsaveparts: (together: boolean, format: 'stl' | '3mf' | 'obj') => Promise<SavedParts | null>;
    onclose: () => void;
  }

  let { name, changes, overReason, onsave, cuts, onsaveparts, onclose }: Props = $props();

  let busy = $state<'over' | 'copy' | 'one' | 'each' | null>(null);
  let error = $state<string | null>(null);
  let saved = $state<SavedModel | null>(null);
  let savedParts = $state<{ parts: SavedParts; together: boolean } | null>(null);
  /** Format of the pieces saved one file each; in one file, the name picked says. */
  let format = $state<'stl' | '3mf' | 'obj'>('stl');
  let dialog: HTMLDivElement;

  $effect(() => dialog.focus());

  async function save(copy: boolean) {
    if (busy) return;
    busy = copy ? 'copy' : 'over';
    error = null;
    try {
      const result = await onsave(copy);
      if (result) saved = result;
    } catch (e) {
      error = String(e);
    } finally {
      busy = null;
    }
  }

  async function saveParts(together: boolean) {
    if (busy) return;
    busy = together ? 'one' : 'each';
    error = null;
    try {
      const result = await onsaveparts(together, together ? '3mf' : format);
      if (result) savedParts = { parts: result, together };
    } catch (e) {
      error = String(e);
    } finally {
      busy = null;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    // Keep keys away from the viewer underneath.
    e.stopPropagation();
    if (e.key === 'Escape' && !busy) onclose();
  }
</script>

<div class="backdrop" role="presentation" onclick={() => !busy && onclose()}>
  <div
    bind:this={dialog}
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-label="Save changes"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    {onkeydown}
  >
    {#if savedParts}
      {@const { parts, together } = savedParts}
      <header>Saved</header>
      {#if together}
        <p>The pieces were saved to <b>{parts.names[0]}</b>.</p>
      {:else}
        <p>{parts.names.length} pieces were saved in <b>{parts.folder}</b>:</p>
        <ul class="names">
          {#each parts.names as file (file)}
            <li>{file}</li>
          {/each}
        </ul>
        <p class="note">In a folder of the library, they show up as a group of their own.</p>
      {/if}
      {#if parts.failedHoles > 0}
        <p class="warn">
          {parts.failedHoles}
          {parts.failedHoles === 1 ? 'hole' : 'holes'} could not be cut cleanly and {parts.failedHoles === 1
            ? 'was'
            : 'were'} left out.
        </p>
      {/if}
      <div class="buttons">
        <button class="primary" onclick={onclose}>Done</button>
      </div>
    {:else if saved}
      <header>Saved</header>
      <p>The changes were saved to <b>{saved.name}</b>.</p>
      {#if saved.failedHoles > 0}
        <p class="warn">
          {saved.failedHoles}
          {saved.failedHoles === 1 ? 'hole' : 'holes'} could not be cut cleanly and {saved.failedHoles === 1
            ? 'was'
            : 'were'} left out.
        </p>
      {/if}
      <div class="buttons">
        <button class="primary" onclick={onclose}>Done</button>
      </div>
    {:else}
      <header>Save changes to {name}?</header>
      {#if changes.length > 0}
        <ul>
          {#each changes as change (change)}
            <li>{change}</li>
          {/each}
        </ul>
      {:else}
        <p class="note">No changes: the model is written as it is, resting on the bed.</p>
      {/if}
      <p class="note">
        Only the shape is written: colors, textures and other data in the file are not kept. Segment parts are not
        saved{cuts > 0 ? ', the pieces of the cuts only below' : ''}.
      </p>
      {#if overReason}
        <p class="note">{overReason}</p>
      {/if}
      {#if error}<p class="error">{error}</p>{/if}
      <div class="buttons">
        <button onclick={onclose} disabled={busy !== null}>Cancel</button>
        <button onclick={() => save(true)} disabled={busy !== null} title="Pick where to save a copy">
          {busy === 'copy' ? 'Saving…' : 'Save as copy…'}
        </button>
        <button
          class="danger"
          onclick={() => save(false)}
          disabled={busy !== null || overReason !== null}
          title="Replace the model's file with the changed model"
        >
          {busy === 'over' ? 'Saving…' : 'Save over this file'}
        </button>
      </div>
      {#if cuts > 0}
        <div class="pieces">
          <header>Save the pieces instead</header>
          <p class="note">
            The model cut by {cuts === 1 ? 'its cut' : `its ${cuts} cuts`}, with the changes above and the connectors.
            In one file they lie side by side (a 3MF keeps each an object of its own). One file each goes in a folder
            you pick, named after the model, never over another file.
          </p>
          <div class="buttons">
            <select bind:value={format} disabled={busy !== null} aria-label="Format of each piece">
              <option value="stl">STL</option>
              <option value="3mf">3MF</option>
              <option value="obj">OBJ</option>
            </select>
            <button onclick={() => saveParts(false)} disabled={busy !== null} title="Pick a folder to save each piece in">
              {busy === 'each' ? 'Saving…' : 'One file each…'}
            </button>
            <button
              class="primary"
              onclick={() => saveParts(true)}
              disabled={busy !== null}
              title="Pick where to save every piece in one file"
            >
              {busy === 'one' ? 'Saving…' : 'All in one file…'}
            </button>
          </div>
        </div>
      {/if}
    {/if}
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
    width: 420px;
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
    overflow-wrap: anywhere;
  }

  p,
  ul {
    margin: 0;
  }

  ul {
    padding-left: 18px;
  }

  .note {
    font-size: 12px;
    color: var(--muted);
  }

  .warn {
    color: #d9a240;
  }

  .error {
    color: var(--danger);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .pieces {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 4px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }

  .names {
    max-height: 120px;
    overflow-y: auto;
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

  .danger {
    border-color: var(--danger);
    color: var(--danger);
  }
</style>
