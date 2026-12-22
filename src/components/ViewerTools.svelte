<script lang="ts" module>
  export type Tool = 'model' | 'repair' | 'thickness' | 'hollow' | 'fill' | 'drill' | 'segment' | 'orient';
</script>

<script lang="ts">
  // Floating actions over the scene, like a slicer's toolbar. The side panel shows
  // the settings of the one picked.

  interface Props {
    tool: Tool;
    /** False while several parts are shown together. */
    canHollow: boolean;
    ontool: (tool: Tool) => void;
    /** False while no single model is on screen. */
    canSave: boolean;
    /** Opens the dialog to save the changes; not an action of its own. */
    onsave: () => void;
  }

  let { tool, canHollow, canSave, ontool, onsave }: Props = $props();
</script>

<div class="tools" role="toolbar" aria-label="Actions">
  <button
    class:active={tool === 'model'}
    onclick={() => ontool('model')}
    aria-pressed={tool === 'model'}
    title="Size and layers of the model"
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <path d="M12 3l8 4.5v9L12 21l-8-4.5v-9L12 3z" />
      <path d="M4 7.5l8 4.5 8-4.5M12 12v9" />
    </svg>
    <span>Model</span>
  </button>
  <button
    class:active={tool === 'repair'}
    onclick={() => ontool('repair')}
    disabled={!canHollow}
    aria-pressed={tool === 'repair'}
    title={canHollow ? 'Check the model for shells, holes and bad triangles' : 'Show a single part to check it'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <path
        d="M14.5 4.5a4 4 0 00-5 5L4 15a2.1 2.1 0 003 3l5.5-5.5a4 4 0 005-5l-2.5 2.5-2.5-.5-.5-2.5 2.5-2.5z"
      />
    </svg>
    <span>Repair</span>
  </button>
  <button
    class:active={tool === 'thickness'}
    onclick={() => ontool('thickness')}
    disabled={!canHollow}
    aria-pressed={tool === 'thickness'}
    title={canHollow ? 'Find walls too thin to print' : 'Show a single part to measure its walls'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <path d="M5 4v16M19 4v16M8 12h8M10.5 9.5L8 12l2.5 2.5M13.5 9.5L16 12l-2.5 2.5" />
    </svg>
    <span>Thickness</span>
  </button>
  <button
    class:active={tool === 'hollow'}
    onclick={() => ontool('hollow')}
    disabled={!canHollow}
    aria-pressed={tool === 'hollow'}
    title={canHollow ? 'Hollow the model to save resin' : 'Show a single part to hollow it'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <ellipse cx="12" cy="6" rx="7" ry="2.5" />
      <path d="M5 6v12c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5V6" />
      <ellipse cx="12" cy="6" rx="4" ry="1.2" />
    </svg>
    <span>Hollow</span>
  </button>
  <button
    class:active={tool === 'fill'}
    onclick={() => ontool('fill')}
    disabled={!canHollow}
    aria-pressed={tool === 'fill'}
    title={canHollow ? 'Fill cavities of the hollowing back to solid' : 'Show a single part to fill its cavities'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <path d="M5 10l7-7 7 7-7 7-7-7z" />
      <path d="M5 10h14" />
      <path d="M19.5 14.5c0 0-1.5 2-1.5 3a1.5 1.5 0 003 0c0-1-1.5-3-1.5-3z" />
    </svg>
    <span>Fill Cavity</span>
  </button>
  <button
    class:active={tool === 'drill'}
    onclick={() => ontool('drill')}
    disabled={!canHollow}
    aria-pressed={tool === 'drill'}
    title={canHollow ? 'Drill holes to drain the cavities of the hollowing' : 'Show a single part to drill it'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <path d="M8 3h8v5H8z" />
      <path d="M10 8h4v3l-2 2-2-2z" />
      <path d="M12 13v8M10 15.5l4-1.5M10 18.5l4-1.5" />
    </svg>
    <span>Drill Holes</span>
  </button>
  <button
    class:active={tool === 'segment'}
    onclick={() => ontool('segment')}
    disabled={!canHollow}
    aria-pressed={tool === 'segment'}
    title={canHollow ? 'Find the parts of the model, or cut it into pieces to print apart' : 'Show a single part to segment it'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <circle cx="12" cy="6" r="3" />
      <path d="M8.5 11h7l1 6h-9l1-6z" />
      <path d="M8.5 12.5L5 16M15.5 12.5L19 16M10 17v4M14 17v4" />
    </svg>
    <span>Segment</span>
    <span class="beta">beta</span>
  </button>
  <button
    class:active={tool === 'orient'}
    onclick={() => ontool('orient')}
    disabled={!canHollow}
    aria-pressed={tool === 'orient'}
    title={canHollow ? 'Find the best way to lay the model for printing' : 'Show a single part to orient it'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <circle cx="12" cy="12" r="8" />
      <path d="M12 4v3M12 17v3M4 12h3M17 12h3" />
      <path d="M14.5 9.5l-1.5 3.5-3.5 1.5 1.5-3.5z" />
    </svg>
    <span>Orient</span>
  </button>
  <button
    onclick={onsave}
    disabled={!canSave}
    title={canSave ? 'Save the changes, over the file or as a copy' : 'Show a single part to save it'}
  >
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <path d="M5 4h11l3 3v12a1 1 0 01-1 1H6a1 1 0 01-1-1V4z" />
      <path d="M8 4v5h7V4M8 20v-6h8v6" />
    </svg>
    <span>Save</span>
  </button>
</div>

<style>
  .tools {
    position: absolute;
    top: 12px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    gap: 4px;
    padding: 4px;
    border-radius: 10px;
    background: color-mix(in srgb, var(--panel) 65%, transparent);
    border: 1px solid color-mix(in srgb, var(--border) 70%, transparent);
    backdrop-filter: blur(6px);
  }

  button {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    min-width: 60px;
    padding: 6px 8px 5px;
    border-radius: 7px;
    border-color: transparent;
    background: transparent;
    color: var(--muted);
    font-size: 11px;
  }

  button:hover:not(:disabled) {
    color: var(--text);
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }

  button.active {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }

  button:disabled {
    opacity: 0.4;
  }

  .beta {
    position: absolute;
    top: 2px;
    right: 3px;
    font-size: 7px;
    font-weight: 700;
    line-height: 1;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    opacity: 0.8;
  }

  svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linejoin: round;
  }
</style>
