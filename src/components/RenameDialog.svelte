<script lang="ts">
  interface Props {
    name: string;
    title?: string;
    /** Select the name without its extension, as file managers do. */
    keepExtension?: boolean;
    /** Rejects with a message when the name cannot be used. */
    onsubmit: (name: string) => Promise<void>;
    onclose: () => void;
  }

  let { name, title = 'Rename file', keepExtension = true, onsubmit, onclose }: Props = $props();

  let input: HTMLInputElement;
  let error = $state<string | null>(null);
  let busy = $state(false);

  $effect(() => {
    input.focus();
    const dot = keepExtension ? input.value.lastIndexOf('.') : -1;
    input.setSelectionRange(0, dot > 0 ? dot : input.value.length);
  });

  async function submit() {
    if (busy) return;
    busy = true;
    error = null;
    try {
      await onsubmit(input.value);
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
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
    aria-label={title}
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    {onkeydown}
  >
    <header>{title}</header>
    <input bind:this={input} value={name} spellcheck="false" autocomplete="off" />
    {#if error}<p class="error">{error}</p>{/if}
    <div class="buttons">
      <button onclick={onclose}>Cancel</button>
      <button class="primary" onclick={submit} disabled={busy}>Rename</button>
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
    width: 380px;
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

  input {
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
