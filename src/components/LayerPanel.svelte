<script lang="ts">
  // Viewer side panel: the layer preview slider, like a slicer's, and the viewer
  // settings. Nothing is sliced: the model is only cut at the chosen height.
  import { LAYER_HEIGHT } from '../lib/viewerSettings';

  interface Props {
    /** Height of the model above the bed, in mm; 0 while nothing is shown. */
    height: number;
    layerHeight: number;
    /** Layer at the top of the preview; null shows the whole model. */
    layer: number | null;
    count: number;
    onlayer: (layer: number | null) => void;
    onlayerheight: (value: number) => void;
  }

  let { height, layerHeight, layer, count, onlayer, onlayerheight }: Props = $props();

  let track: HTMLDivElement;
  let dragging = false;

  const shown = $derived(layer ?? count);
  const fraction = $derived(count > 0 ? shown / count : 1);
  const z = $derived(layer === null ? height : Math.min(layer * layerHeight, height));

  /** Layer under a pointer at `y`, the bottom of the track being the first. */
  function layerAt(y: number): number {
    const rect = track.getBoundingClientRect();
    const f = Math.min(1, Math.max(0, (rect.bottom - y) / rect.height));
    return Math.max(1, Math.round(f * count));
  }

  function go(next: number) {
    onlayer(next >= count ? null : next);
  }

  function pointerdown(e: PointerEvent) {
    if (count === 0 || e.button !== 0) return;
    dragging = true;
    track.setPointerCapture(e.pointerId);
    go(layerAt(e.clientY));
  }

  function pointermove(e: PointerEvent) {
    if (dragging) go(layerAt(e.clientY));
  }

  function pointerup(e: PointerEvent) {
    dragging = false;
    if (track.hasPointerCapture(e.pointerId)) track.releasePointerCapture(e.pointerId);
  }

  function wheel(e: WheelEvent) {
    if (count === 0 || e.deltaY === 0) return;
    const step = e.shiftKey ? 10 : 1;
    go(Math.min(count, Math.max(1, shown + (e.deltaY < 0 ? step : -step))));
  }

  function setLayerHeight(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    const clamped = Number.isFinite(value)
      ? Math.min(LAYER_HEIGHT.max, Math.max(LAYER_HEIGHT.min, value))
      : layerHeight;
    input.value = String(clamped);
    if (clamped !== layerHeight) onlayerheight(clamped);
  }

  const mm = (v: number) => (v < 10 ? v.toFixed(2) : v.toFixed(1));
</script>

<aside class="layers" aria-label="Layers">
  <strong>Layers</strong>

  <label class="field" title="Layer height of the preview, as set in the slicer">
    <span>Layer height</span>
    <span class="value">
      <input
        type="number"
        min={LAYER_HEIGHT.min}
        max={LAYER_HEIGHT.max}
        step="0.01"
        value={layerHeight}
        onchange={setLayerHeight}
      />
      <span class="unit">mm</span>
    </span>
  </label>

  <dl>
    <dt>Height</dt>
    <dd>{count > 0 ? `${mm(z)} mm` : '–'}</dd>
    <dt>Layer</dt>
    <dd>{count > 0 ? `${shown.toLocaleString()} / ${count.toLocaleString()}` : '–'}</dd>
  </dl>

  <!-- Arrow keys step through the layers from the viewer itself. -->
  <div
    class="track"
    class:idle={count === 0}
    bind:this={track}
    onpointerdown={pointerdown}
    onpointermove={pointermove}
    onpointerup={pointerup}
    onpointercancel={pointerup}
    onwheel={wheel}
    role="presentation"
    title="Drag or scroll to cut the model at a layer (↑/↓, Shift for 10)"
  >
    <div class="rail"></div>
    <div class="fill" style:height="{fraction * 100}%"></div>
    <div class="thumb" style:bottom="{fraction * 100}%"></div>
  </div>

  <button onclick={() => onlayer(null)} disabled={layer === null} title="Show the whole model">Show all</button>
</aside>

<style>
  .layers {
    width: 160px;
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 10px 12px;
    border-left: 1px solid var(--border);
    background: var(--panel);
    font-size: 13px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    color: var(--muted);
  }

  .value {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .value input {
    width: 100%;
    min-width: 0;
    text-align: right;
  }

  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 2px 8px;
    margin: 0;
    font-variant-numeric: tabular-nums;
  }

  dt {
    color: var(--muted);
  }

  dd {
    margin: 0;
    text-align: right;
    white-space: nowrap;
  }

  .track {
    position: relative;
    flex: 1;
    min-height: 80px;
    margin: 8px 0;
    cursor: ns-resize;
    touch-action: none;
  }

  .track.idle {
    cursor: default;
    opacity: 0.4;
  }

  .rail,
  .fill {
    position: absolute;
    left: 50%;
    bottom: 0;
    width: 6px;
    transform: translateX(-50%);
    border-radius: 3px;
  }

  .rail {
    top: 0;
    background: var(--border);
  }

  .fill {
    background: var(--accent);
  }

  .thumb {
    position: absolute;
    left: 50%;
    width: 28px;
    height: 12px;
    transform: translate(-50%, 50%);
    border-radius: 6px;
    background: var(--text);
    box-shadow: 0 0 0 2px var(--accent);
    pointer-events: none;
  }
</style>
