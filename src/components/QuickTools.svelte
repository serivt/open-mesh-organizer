<script lang="ts">
  // Quick tools floating on the scene, under the layer slider: undo and redo of the
  // viewer's changes, the ruler, views straight along each axis and flat (2D), and locks that keep the scale or the turn of the
  // model from changing (the same locks sit in the side panel).
  import { modKey } from '../lib/platform';
  import LockIcon from './LockIcon.svelte';
  import type { AxisView } from '../viewer/scene';

  interface Props {
    canUndo: boolean;
    canRedo: boolean;
    onundo: () => void;
    onredo: () => void;
    measuring: boolean;
    onmeasure: (on: boolean) => void;
    /** The axis the camera looks along, if straight along one, and whether the view is flat. */
    view: AxisView | null;
    flat: boolean;
    onview: (axis: 'x' | 'y' | 'z') => void;
    onflat: (on: boolean) => void;
    scaleLocked: boolean;
    rotationLocked: boolean;
    onscalelock: (locked: boolean) => void;
    onrotationlock: (locked: boolean) => void;
  }

  let {
    canUndo,
    canRedo,
    onundo,
    onredo,
    measuring,
    onmeasure,
    view,
    flat,
    onview,
    onflat,
    scaleLocked,
    rotationLocked,
    onscalelock,
    onrotationlock,
  }: Props = $props();
</script>

<div class="quick" role="toolbar" aria-label="Quick tools" aria-orientation="vertical">
  <div class="pair">
    <button class="small" onclick={onundo} disabled={!canUndo} title="Undo ({modKey}Z)" aria-label="Undo">
      <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
        <path d="M9 14L4 9l5-5M4 9h10a6 6 0 010 12h-3" />
      </svg>
    </button>
    <button class="small" onclick={onredo} disabled={!canRedo} title="Redo (Shift+{modKey}Z)" aria-label="Redo">
      <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
        <path d="M15 14l5-5-5-5M20 9H10a6 6 0 000 12h3" />
      </svg>
    </button>
  </div>
  <hr />
  <button
    class:active={measuring}
    onclick={() => onmeasure(!measuring)}
    aria-pressed={measuring}
    title={measuring ? 'Stop measuring (M)' : 'Measure: two points on the model, or a circle of a set radius (M)'}
  >
    <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
      <path d="M3 16.5L16.5 3l4.5 4.5L7.5 21z M7 12.5l2 2M10 9.5l1.5 1.5M13 6.5l2 2" />
    </svg>
    <span>Measure</span>
  </button>
  <hr />
  <div class="pair" role="group" aria-label="Look along an axis">
    {#each [{ axis: 'x', plus: 'right', minus: 'left', color: '#e5534b' }, { axis: 'y', plus: 'front', minus: 'back', color: '#5bb86a' }, { axis: 'z', plus: 'top', minus: 'bottom', color: '#5a8ee0' }] as const as a (a.axis)}
      {@const on = view === a.plus || view === a.minus}
      <button
        class="small axis"
        class:active={on}
        style:--axis={a.color}
        onclick={() => onview(a.axis)}
        aria-pressed={on}
        title={view === a.plus
          ? `From the ${a.plus}, along ${a.axis.toUpperCase()}: click for the ${a.minus}`
          : view === a.minus
            ? `From the ${a.minus}, along ${a.axis.toUpperCase()}: click for the ${a.plus}`
            : `Flat view from the ${a.plus}, straight along ${a.axis.toUpperCase()} (again for the ${a.minus})`}
      >
        {view === a.minus ? '−' : ''}{a.axis.toUpperCase()}
      </button>
    {/each}
  </div>
  <button
    class="small flat"
    class:active={flat}
    onclick={() => onflat(!flat)}
    aria-pressed={flat}
    title={flat ? 'Flat view (2D, no perspective): click for perspective' : 'Perspective: click for a flat view, as in 2D'}
  >
    {flat ? '2D' : '3D'}
  </button>
  <hr />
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
  .quick {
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

  .pair {
    display: flex;
    gap: 2px;
  }

  hr {
    width: 100%;
    margin: 0;
    border: none;
    border-top: 1px solid color-mix(in srgb, var(--border) 70%, transparent);
  }

  button {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    min-width: 52px;
    padding: 6px 4px 5px;
    border-radius: 7px;
    border-color: transparent;
    background: transparent;
    color: var(--muted);
    font-size: 10px;
  }

  button.small {
    flex: 1;
    min-width: 0;
    padding: 4px 0;
  }

  button.flat {
    flex: none;
    font-size: 11px;
    font-weight: 600;
  }

  button.axis {
    font-size: 11px;
    font-weight: 700;
    color: var(--axis);
  }

  button.axis.active {
    color: var(--axis);
    background: color-mix(in srgb, var(--axis) 18%, transparent);
    border-color: color-mix(in srgb, var(--axis) 55%, transparent);
  }

  button:hover:not(:disabled) {
    color: var(--text);
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }

  button:disabled {
    opacity: 0.35;
  }

  button.active {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }

  svg {
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
