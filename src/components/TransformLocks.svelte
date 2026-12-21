<script lang="ts">
  // Floating locks on the scene, under the layer slider: keep the scale or the turn
  // of the model from changing. The same locks sit in the side panel.
  import LockIcon from './LockIcon.svelte';

  interface Props {
    scaleLocked: boolean;
    rotationLocked: boolean;
    onscalelock: (locked: boolean) => void;
    onrotationlock: (locked: boolean) => void;
  }

  let { scaleLocked, rotationLocked, onscalelock, onrotationlock }: Props = $props();
</script>

<div class="locks" role="toolbar" aria-label="Locks" aria-orientation="vertical">
  <button
    class:active={scaleLocked}
    onclick={() => onscalelock(!scaleLocked)}
    aria-pressed={scaleLocked}
    title={scaleLocked ? 'Scale locked: click to unlock' : 'Lock the scale'}
  >
    <LockIcon locked={scaleLocked} />
    <span>Scale</span>
  </button>
  <button
    class:active={rotationLocked}
    onclick={() => onrotationlock(!rotationLocked)}
    aria-pressed={rotationLocked}
    title={rotationLocked ? 'Rotation locked: click to unlock' : 'Lock the rotation (hides the rings)'}
  >
    <LockIcon locked={rotationLocked} />
    <span>Rotate</span>
  </button>
</div>

<style>
  /* The bottom half of the right edge; the layer slider keeps the top half. */
  .locks {
    position: absolute;
    right: 8px;
    bottom: 28px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px;
    border-radius: 10px;
    background: color-mix(in srgb, var(--panel) 65%, transparent);
    border: 1px solid color-mix(in srgb, var(--border) 70%, transparent);
    backdrop-filter: blur(6px);
  }

  button {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    min-width: 48px;
    padding: 6px 4px 5px;
    border-radius: 7px;
    border-color: transparent;
    background: transparent;
    color: var(--muted);
    font-size: 10px;
  }

  button:hover {
    color: var(--text);
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }

  button.active {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }
</style>
