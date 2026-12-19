<script lang="ts">
  // Viewer side panel: what is on screen (dimensions, layer of the preview) and the
  // viewer settings. The layer slider itself sits on the scene.
  import { LAYER_HEIGHT } from '../lib/viewerSettings';

  interface Props {
    /** X, Y and Z extents in mm, or null while unknown. */
    size: number[] | null;
    /** Height of the model above the bed, in mm; 0 while nothing is shown. */
    height: number;
    layerHeight: number;
    /** Layer at the top of the preview; null shows the whole model. */
    layer: number | null;
    count: number;
    onlayerheight: (value: number) => void;
  }

  let { size, height, layerHeight, layer, count, onlayerheight }: Props = $props();

  const z = $derived(layer === null ? height : Math.min(layer * layerHeight, height));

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

<aside class="info" aria-label="Model information">
  <section>
    <h4>Dimensions</h4>
    <dl>
      <dt class="x">X</dt>
      <dd>{size ? `${mm(size[0])} mm` : '–'}</dd>
      <dt class="y">Y</dt>
      <dd>{size ? `${mm(size[1])} mm` : '–'}</dd>
      <dt class="z">Z</dt>
      <dd>{size ? `${mm(size[2])} mm` : '–'}</dd>
    </dl>
  </section>

  <section>
    <h4>Layers</h4>
    <dl>
      <dt>Height</dt>
      <dd>{count > 0 ? `${mm(z)} mm` : '–'}</dd>
      <dt>Layer</dt>
      <dd>{count > 0 ? `${(layer ?? count).toLocaleString()} / ${count.toLocaleString()}` : '–'}</dd>
    </dl>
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
  </section>
</aside>

<style>
  .info {
    width: 170px;
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 10px 12px;
    overflow-y: auto;
    border-left: 1px solid var(--border);
    background: var(--panel);
    font-size: 13px;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  h4 {
    margin: 0;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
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

  .x {
    color: #e0605a;
    font-weight: 600;
  }

  .y {
    color: #5bb86a;
    font-weight: 600;
  }

  .z {
    color: #5a8ee0;
    font-weight: 600;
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
</style>
