<script lang="ts">
  // Layer preview slider on the right edge of the scene, like a slicer's.
  // Nothing is sliced: the model is only cut at the chosen layer.

  interface Props {
    /** Layer at the top of the preview; null shows the whole model. */
    layer: number | null;
    count: number;
    onlayer: (layer: number | null) => void;
  }

  let { layer, count, onlayer }: Props = $props();

  let track = $state<HTMLDivElement>();
  let dragging = $state(false);

  const shown = $derived(layer ?? count);
  const fraction = $derived(count > 0 ? shown / count : 1);

  /** Layer under a pointer at `y`, the bottom of the track being the first. */
  function layerAt(y: number): number {
    const rect = track!.getBoundingClientRect();
    const f = Math.min(1, Math.max(0, (rect.bottom - y) / rect.height));
    return Math.max(1, Math.round(f * count));
  }

  function go(next: number) {
    onlayer(next >= count ? null : next);
  }

  function pointerdown(e: PointerEvent) {
    if (e.button !== 0) return;
    dragging = true;
    track?.setPointerCapture(e.pointerId);
    go(layerAt(e.clientY));
  }

  function pointermove(e: PointerEvent) {
    if (dragging) go(layerAt(e.clientY));
  }

  function pointerup(e: PointerEvent) {
    dragging = false;
    if (track?.hasPointerCapture(e.pointerId)) track.releasePointerCapture(e.pointerId);
  }

  function wheel(e: WheelEvent) {
    if (e.deltaY === 0) return;
    const step = e.shiftKey ? 10 : 1;
    go(Math.min(count, Math.max(1, shown + (e.deltaY < 0 ? step : -step))));
  }
</script>

{#if count > 0}
  <!-- Arrow keys step through the layers from the viewer itself. -->
  <div
    class="track"
    class:dragging
    class:cut={layer !== null}
    bind:this={track}
    onpointerdown={pointerdown}
    onpointermove={pointermove}
    onpointerup={pointerup}
    onpointercancel={pointerup}
    onwheel={wheel}
    ondblclick={() => onlayer(null)}
    role="presentation"
    title="Drag or scroll to cut the model at a layer (↑/↓, Shift for 10). Double-click to show it whole."
  >
    <div class="rail"></div>
    <div class="fill" style:height="{fraction * 100}%"></div>
    <div class="thumb" style:bottom="{fraction * 100}%">
      <span class="label">{shown.toLocaleString()}</span>
    </div>
  </div>
{/if}

<style>
  /* The top half of the right edge; the locks sit in the bottom half. */
  .track {
    position: absolute;
    top: 28px;
    bottom: 50%;
    right: 14px;
    width: 24px;
    cursor: ns-resize;
    touch-action: none;
  }

  .rail,
  .fill {
    position: absolute;
    left: 50%;
    bottom: 0;
    width: 2px;
    transform: translateX(-50%);
    border-radius: 1px;
    transition: width 0.12s;
  }

  .rail {
    top: 0;
    background: color-mix(in srgb, var(--text) 18%, transparent);
  }

  .fill {
    background: color-mix(in srgb, var(--accent) 70%, transparent);
  }

  .track:hover .rail,
  .track:hover .fill,
  .dragging .rail,
  .dragging .fill {
    width: 4px;
  }

  .thumb {
    position: absolute;
    left: 50%;
    width: 12px;
    height: 12px;
    transform: translate(-50%, 50%);
    border-radius: 50%;
    background: var(--text);
    box-shadow: 0 0 0 2px var(--accent);
    pointer-events: none;
  }

  /* The layer number beside the thumb, only while cutting or touching it. */
  .label {
    position: absolute;
    right: 18px;
    top: 50%;
    transform: translateY(-50%);
    padding: 1px 6px;
    border-radius: 4px;
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    color: var(--text);
    background: color-mix(in srgb, var(--panel) 85%, transparent);
    opacity: 0;
    transition: opacity 0.12s;
  }

  .cut .label,
  .track:hover .label,
  .dragging .label {
    opacity: 1;
  }
</style>
