<script lang="ts" module>
  import type { CutOutcome, PlaneCut } from '../lib/types';

  /** What the Cut mode of the Segment action shows. */
  export interface CutView {
    cuts: PlaneCut[];
    /** The cut picked, with arrows on the scene. */
    picked: number | null;
    /** A line is being drawn across the model. */
    drawing: boolean;
    /** The picked cut's pin is being put where the next click on its plane is. */
    placing: boolean;
    /** Why the last line made no cut. */
    hint: string | null;
    gizmo: 'move' | 'turn';
    printer: 'resin' | 'fdm';
    clearance: number;
    gap: number;
    busy: boolean;
    error: string | null;
    /** The pieces as last cut: volumes in mm³ (as scaled) and what each cut did. */
    result: { volumes: number[]; outcomes: CutOutcome[]; holes: number } | null;
    /** The cuts or changes moved on since. */
    stale: boolean;
  }

  export interface CutActions {
    ondraw: (on: boolean) => void;
    onplace: (on: boolean) => void;
    onpick: (id: number | null) => void;
    onchange: (id: number, patch: Partial<Omit<PlaneCut, 'id'>>) => void;
    ondelete: (id: number) => void;
    ongizmo: (mode: 'move' | 'turn') => void;
    onprinter: (printer: 'resin' | 'fdm') => void;
    onclearance: (value: number) => void;
    ongap: (value: number) => void;
    onbuild: () => void;
  }
</script>

<script lang="ts">
  // Viewer side panel with the settings of the action picked on the scene: the
  // model's scale and layer, or its hollowing. The layer slider itself sits on the
  // scene. Scaling and hollowing only change the view: the file is never touched.
  import {
    BRUSH_SIZE,
    CUT_CLEARANCE,
    CUT_DIAMETER,
    CUT_GAP,
    CUT_LENGTH,
    DRILL_DIAMETER,
    HOLLOW_WALL,
    LAYER_HEIGHT,
    MIN_WALL,
    PANEL_WIDTH,
    SEGMENT_SENSITIVITY,
  } from '../lib/viewerSettings';
  import type { HollowResult, RepairFix, RepairResult, SegmentResult, SegmentSettings } from '../lib/types';
  import { cavityColor, MAX_CUT_HOLES, segmentColor, type Hole } from '../viewer/scene';
  import type { PoolSpot } from '../viewer/pooling';
  import { bestOf, better, type OrientParts, type Survey } from '../viewer/orient';
  import type { Tool } from './ViewerTools.svelte';
  import LockIcon from './LockIcon.svelte';

  interface Props {
    tool: Tool;
    /** X, Y and Z extents in the file, in mm, or null while unknown. */
    size: number[] | null;
    /** Scale per axis, 1 being the file's size. */
    scale: number[];
    /** Scaling one axis scales the others alike. */
    uniform: boolean;
    onscale: (scale: number[]) => void;
    onuniform: (uniform: boolean) => void;
    /** Turn in degrees about X, Y and Z, applied in that order. */
    rotation: [number, number, number];
    onrotation: (degrees: [number, number, number]) => void;
    /** Locks keep the scale or the turn from changing until unlocked. */
    scaleLocked: boolean;
    rotationLocked: boolean;
    onscalelock: (locked: boolean) => void;
    onrotationlock: (locked: boolean) => void;
    /** Height of the model above the bed, in mm; 0 while nothing is shown. */
    height: number;
    layerHeight: number;
    /** Layer at the top of the preview; null shows the whole model. */
    layer: number | null;
    count: number;
    onlayerheight: (value: number) => void;
    /** False while several parts are shown together. */
    canHollow: boolean;
    /** Wall thickness in the field, in mm. */
    hollowWall: number;
    /** Wall thickness applied, in mm, or null while solid. */
    hollowApplied: number | null;
    /** Cavities the app hollowed when it saved the model, shown until a hollowing is applied. */
    hollowExisting: { count: number; wall: number | null } | null;
    hollowBusy: boolean;
    hollowError: string | null;
    hollowResult: HollowResult | null;
    /** The model see-through with its cavities in color. */
    showCavities: boolean;
    oncavities: (show: boolean) => void;
    /** Cavities filled back to solid, by index. */
    filled: number[];
    onfill: (indices: number[]) => void;
    /** The cavities ticked to fill, as they change. */
    onselect: (indices: number[]) => void;
    onunfill: () => void;
    onhollowwall: (value: number) => void;
    onapply: () => void;
    onremove: () => void;
    /** Sensitivity in the field, in %. */
    segmentSensitivity: number;
    /** Cut at the surface's folds instead of by thickness, in the field. */
    segmentCreases: boolean;
    /** One border per contact between two parts, in the field. */
    segmentClean: boolean;
    /** The segmentation applied, or null while whole. */
    segmentApplied: SegmentSettings | null;
    segmentBusy: boolean;
    segmentError: string | null;
    segmentResult: SegmentResult | null;
    onsegmentsensitivity: (value: number) => void;
    onsegmentcreases: (on: boolean) => void;
    onsegmentclean: (on: boolean) => void;
    onsegment: () => void;
    /** The parts as merged, each named by its first part. */
    segmentParts: { index: number; volume: number; triangles: number }[];
    /** Some parts were merged in the list. */
    segmentMerged: boolean;
    /** The parts ticked or pointed at, to bring out in the scene; null when none. */
    onsegmenthighlight: (parts: number[] | null) => void;
    onmergeparts: (parts: number[]) => void;
    onunmerge: () => void;
    /** The brush paints segment parts. */
    painting: boolean;
    /** The part the brush paints. */
    brushPart: number;
    /** Brush radius, in mm. */
    brushSize: number;
    onpainting: (on: boolean) => void;
    /** Picks the part to paint with; -1 for a new one. */
    onbrushpart: (part: number) => void;
    onbrushsize: (value: number) => void;
    /** The parts as objects of their own, apart or together; `none` while one piece. */
    split: 'none' | 'apart' | 'together';
    /** How far apart, in mm, up to `splitMax`. */
    splitDistance: number;
    splitMax: number;
    /** The part shown alone, if any. */
    splitSolo: number | null;
    /** The cuts are being closed. */
    splitBusy: boolean;
    /** Pairs of parts whose cut stayed open; null until known. */
    splitOpen: [number, number][] | null;
    /** Cuts moved onto a plane and capped as they bend, to close them. */
    splitMoved: number;
    splitCurved: number;
    /** Why the cuts could not be closed, if they could not. */
    splitError: string | null;
    onsplit: (mode: 'none' | 'apart' | 'together') => void;
    /** The borders between the parts made into cuts of the Cut mode. */
    onbordercuts: () => void;
    onsplitdistance: (value: number) => void;
    onsplitsolo: (part: number | null) => void;
    onunsegment: () => void;
    /** Finding parts by itself, or cutting the model with planes. */
    segmentMode: 'parts' | 'cut';
    onsegmentmode: (mode: 'parts' | 'cut') => void;
    cut: CutView;
    cutActions: CutActions;
    /** The check of the Repair action, while it runs and once done. */
    repairBusy: boolean;
    repairError: string | null;
    repairResult: RepairResult | null;
    /** Brings out one shell in the scene; null shows all. */
    onrepairhighlight: (shell: number | null) => void;
    /** The Orient action: the survey of every side facing the plate, and the side facing it now. */
    orientSurvey: Survey | null;
    /** The model was scaled since the survey. */
    orientStale: boolean;
    orientBusy: boolean;
    orientError: string | null;
    orientNow: { parts: OrientParts; score: number } | null;
    showOrientSphere: boolean;
    showOrientMap: boolean;
    onorientanalyze: () => void;
    /** Turns the model so `down` (of the scaled model) faces the plate. */
    onorientapply: (down: [number, number, number]) => void;
    onorientsphere: (on: boolean) => void;
    onorientmap: (on: boolean) => void;
    onrepaircheck: () => void;
    /** The Thickness action: the walls measured, how thin is too thin, and what it comes to. */
    thicknessBusy: boolean;
    thicknessError: string | null;
    /** Share of the surface on walls under `minWall`, and the thinnest wall, in mm; null until measured. */
    thicknessResult: { thin: number; thinnest: number | null; unknown: number } | null;
    /** The model was scaled since the walls were measured. */
    thicknessStale: boolean;
    minWall: number;
    onminwall: (value: number) => void;
    onthicknesscheck: () => void;
    /** The model repaired for the view, while worked out and once done, and whether it shows. */
    repairFix: RepairFix | null;
    repairFixBusy: boolean;
    repairFixError: string | null;
    repairedShown: boolean;
    onrepairfix: () => void;
    onrepairedshown: (shown: boolean) => void;
    /** Holes drilled to drain the cavities, the width of the next ones, in mm. */
    holes: Hole[];
    drillDiameter: number;
    ondrilldiameter: (value: number) => void;
    onremovehole: (index: number) => void;
    onclearholes: () => void;
    /** Brings out one hole in the scene; null shows all alike. */
    onholehighlight: (index: number | null) => void;
    /** The holes cut through the model on screen rather than marked. */
    holesCut: boolean;
    onholescut: (cut: boolean) => void;
    /** Deepest pool per cavity once worked out (null before), and whether the turn or holes changed since. */
    poolDeepest: number[] | null;
    poolStale: boolean;
    poolingShown: boolean;
    poolingBusy: boolean;
    onfindpools: () => void;
    /** The bottom of each pool, deepest first, and drilling a hole to drain one. */
    poolSpots: PoolSpot[];
    /** The heat map: how deep liquid stands, or where a hole would let out the most. */
    poolView: 'depth' | 'impact';
    onpoolview: (view: 'depth' | 'impact') => void;
    ondrillspot: (spot: PoolSpot) => void;
    onpoolingshown: (shown: boolean) => void;
    /** Width in px; dragging the left edge changes it. */
    width: number;
    onwidth: (width: number) => void;
  }

  let {
    tool,
    size,
    scale,
    uniform,
    onscale,
    onuniform,
    rotation,
    onrotation,
    scaleLocked,
    rotationLocked,
    onscalelock,
    onrotationlock,
    height,
    layerHeight,
    layer,
    count,
    onlayerheight,
    canHollow,
    hollowWall,
    hollowApplied,
    hollowExisting,
    hollowBusy,
    hollowError,
    hollowResult,
    showCavities,
    oncavities,
    filled,
    onfill,
    onselect,
    onunfill,
    onhollowwall,
    onapply,
    onremove,
    segmentSensitivity,
    segmentCreases,
    segmentClean,
    segmentApplied,
    segmentBusy,
    segmentError,
    segmentResult,
    onsegmentsensitivity,
    onsegmentcreases,
    onsegmentclean,
    onsegment,
    segmentParts,
    segmentMerged,
    onsegmenthighlight,
    onmergeparts,
    onunmerge,
    painting,
    brushPart,
    brushSize,
    onpainting,
    onbrushpart,
    onbrushsize,
    split,
    splitDistance,
    splitMax,
    splitSolo,
    splitBusy,
    splitOpen,
    splitMoved,
    splitCurved,
    splitError,
    onsplit,
    onbordercuts,
    onsplitdistance,
    onsplitsolo,
    onunsegment,
    segmentMode,
    onsegmentmode,
    cut,
    cutActions,
    repairBusy,
    repairError,
    repairResult,
    onrepairhighlight,
    orientSurvey,
    orientStale,
    orientBusy,
    orientError,
    orientNow,
    showOrientSphere,
    showOrientMap,
    onorientanalyze,
    onorientapply,
    onorientsphere,
    onorientmap,
    onrepaircheck,
    thicknessBusy,
    thicknessError,
    thicknessResult,
    thicknessStale,
    minWall,
    onminwall,
    onthicknesscheck,
    repairFix,
    repairFixBusy,
    repairFixError,
    repairedShown,
    onrepairfix,
    onrepairedshown,
    holes,
    drillDiameter,
    ondrilldiameter,
    onremovehole,
    onclearholes,
    onholehighlight,
    holesCut,
    onholescut,
    poolDeepest,
    poolStale,
    poolingShown,
    poolingBusy,
    onfindpools,
    poolSpots,
    poolView,
    onpoolview,
    ondrillspot,
    onpoolingshown,
    width,
    onwidth,
  }: Props = $props();

  /** Parts ticked in the list, and the one under the pointer. */
  let ticked = $state<number[]>([]);
  let pointed = $state<number | null>(null);
  // A new or merged list starts with nothing ticked.
  $effect(() => {
    segmentParts;
    ticked = [];
    pointed = null;
  });
  // Ticked and pointed parts stand out in the scene; with none, all look alike.
  $effect(() => {
    const parts = pointed === null ? ticked : [...ticked, pointed];
    onsegmenthighlight(parts.length > 0 ? parts : null);
  });

  function setBrushSize(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    const clamped = Number.isFinite(value) ? Math.min(BRUSH_SIZE.max, Math.max(BRUSH_SIZE.min, value)) : brushSize;
    input.value = String(clamped);
    if (clamped !== brushSize) onbrushsize(clamped);
  }

  function tick(part: number, on: boolean) {
    ticked = on ? [...ticked, part] : ticked.filter((p) => p !== part);
  }

  const splitOn = $derived(split !== 'none');

  /** The problems of the check, each with how many there are; none means ready to slice. */
  const repairProblems = $derived.by(() => {
    const r = repairResult;
    if (!r) return [];
    const extra = r.shellCount - 1;
    return [
      { label: 'Extra shells', count: extra, hint: 'Pieces not joined to the main one: floating bits or parts inside' },
      { label: 'Holes', count: r.holes, hint: `Runs of open edges (${r.openEdges}), in orange: the surface does not close` },
      { label: 'Non-manifold edges', count: r.nonManifold, hint: 'Edges shared by more than two triangles, in magenta' },
      { label: 'Flipped triangles', count: r.flipped, hint: 'Facing the other way from their neighbours, in red' },
      { label: 'Degenerate triangles', count: r.degenerate, hint: 'Without area, in red' },
      { label: 'Duplicated triangles', count: r.duplicate, hint: 'The same triangle twice, in red' },
    ];
  });
  const inverted = $derived(repairResult?.shells.some((s) => s.inverted) ?? false);
  const repairClean = $derived(repairProblems.every((p) => p.count === 0) && !inverted);
  /** What the repair did and what it left, as rows with their counts. */
  const repairFixed = $derived(
    repairFix
      ? [
          { label: 'Shells removed', count: repairFix.fixed.shells, hint: 'Inside another shell, or specks' },
          { label: 'Triangles removed', count: repairFix.fixed.triangles, hint: 'Degenerate, duplicated or sticking into a hole' },
          { label: 'Triangles turned', count: repairFix.fixed.flipped, hint: 'Flipped, or of a shell inside out' },
          { label: 'Holes closed', count: repairFix.fixed.holes, hint: 'Patched with the least area' },
        ].filter((r) => r.count > 0)
      : [],
  );
  const repairLeft = $derived(
    repairFix
      ? [
          { label: 'Extra shells', count: repairFix.left.shells - 1 },
          { label: 'Holes', count: repairFix.left.holes },
          { label: 'Non-manifold edges', count: repairFix.left.nonManifold },
          { label: 'Flipped triangles', count: repairFix.left.flipped },
          { label: 'Degenerate triangles', count: repairFix.left.degenerate },
          { label: 'Duplicated triangles', count: repairFix.left.duplicate },
        ].filter((r) => r.count > 0)
      : [],
  );

  /** Volumes come at the file's size; scaling grows them by the product of the ratios. */
  const scaleVolume = $derived(scale[0] * scale[1] * scale[2]);

  function setSensitivity(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    const clamped = Number.isFinite(value)
      ? Math.round(Math.min(SEGMENT_SENSITIVITY.max, Math.max(SEGMENT_SENSITIVITY.min, value)))
      : segmentSensitivity;
    input.value = String(clamped);
    if (clamped !== segmentSensitivity) onsegmentsensitivity(clamped);
  }

  /** Pointer x and width when the drag began. */
  let drag = $state<{ x: number; width: number } | null>(null);

  function resizeStart(e: PointerEvent) {
    if (e.button !== 0) return;
    drag = { x: e.clientX, width };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function resizeMove(e: PointerEvent) {
    if (!drag) return;
    // The panel grows towards the left.
    const next = drag.width + drag.x - e.clientX;
    onwidth(Math.round(Math.min(PANEL_WIDTH.max, Math.max(PANEL_WIDTH.min, next))));
  }

  function resizeEnd() {
    drag = null;
  }

  /** Ratio limits, as factors. */
  const RATIO = { min: 0.01, max: 10 };
  const AXES = [
    { name: 'X', color: '#e0605a' },
    { name: 'Y', color: '#5bb86a' },
    { name: 'Z', color: '#5a8ee0' },
  ];

  /** Cavities still hollow, with their index in the hollowing (and so their color). */
  const openCavities = $derived(
    (hollowResult?.cavities ?? []).map((c, index) => ({ ...c, index })).filter((c) => !filled.includes(c.index)),
  );
  const openVolume = $derived(openCavities.reduce((n, c) => n + c.volume, 0));
  /** Cavities ticked to fill; every open one by default. */
  let checked = $state<number[]>([]);
  $effect(() => {
    checked = openCavities.map((c) => c.index);
  });

  $effect(() => onselect(checked));

  /** The best ways to lay the model, really different from each other. */
  const orientBest = $derived(orientSurvey ? bestOf(orientSurvey, 3) : []);
  /** How an orientation's score reads: 0 the best of the model's, 1 the worst. */
  const verdict = (score: number) =>
    score < 0.25 ? { word: 'Good', color: '#2fbf71' } : score < 0.55 ? { word: 'Fair', color: '#d9a240' } : { word: 'Poor', color: '#e5484d' };
  const down = (survey: Survey, i: number) =>
    [survey.downs[i * 3], survey.downs[i * 3 + 1], survey.downs[i * 3 + 2]] as [number, number, number];

  /** Holes into each open cavity; a hole into a filled one drains nothing. */
  const drains = $derived.by(() => {
    const count = new Map<number, number>();
    for (const hole of holes) {
      if (hole.cavity !== null && !filled.includes(hole.cavity)) count.set(hole.cavity, (count.get(hole.cavity) ?? 0) + 1);
    }
    return count;
  });
  const undrained = $derived(openCavities.filter((c) => !drains.has(c.index)).length);

  function setDrillDiameter(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    const clamped = Number.isFinite(value)
      ? Math.min(DRILL_DIAMETER.max, Math.max(DRILL_DIAMETER.min, value))
      : drillDiameter;
    input.value = String(clamped);
    if (clamped !== drillDiameter) ondrilldiameter(clamped);
  }

  function setMinWall(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    const clamped = Number.isFinite(value) ? Math.min(MIN_WALL.max, Math.max(MIN_WALL.min, value)) : minWall;
    input.value = String(clamped);
    if (clamped !== minWall) onminwall(clamped);
  }

  function toggleChecked(index: number, on: boolean) {
    checked = on ? [...checked, index] : checked.filter((i) => i !== index);
  }

  const z = $derived(layer === null ? height : Math.min(layer * layerHeight, height));
  const scaled = $derived(scale.some((f) => f !== 1));
  /** Largest side of the model as scaled, in mm. */
  const largest = $derived(size ? Math.max(...size.map((s, i) => s * scale[i])) : null);
  /** Under this many mm across, a model was most likely saved in other units. */
  const TINY = 10;

  /** Reads a number field; puts the shown value back when it is not a positive number. */
  function read(e: Event, shown: string): number | null {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    if (Number.isFinite(value) && value > 0) return value;
    input.value = shown;
    return null;
  }

  function setRatio(axis: number, factor: number, input: HTMLInputElement) {
    const f = Math.min(RATIO.max, Math.max(RATIO.min, factor));
    onscale(uniform ? [f, f, f] : scale.map((old, i) => (i === axis ? f : old)));
    // The field keeps what was typed when the value does not change.
    input.value = input.dataset.kind === 'ratio' ? pct(f) : mm(size![axis] * f);
  }

  function setSize(axis: number, e: Event) {
    if (!size || size[axis] <= 0) return;
    const value = read(e, mm(size[axis] * scale[axis]));
    if (value !== null) setRatio(axis, value / size[axis], e.currentTarget as HTMLInputElement);
  }

  function setPercent(axis: number, e: Event) {
    const value = read(e, pct(scale[axis]));
    if (value !== null) setRatio(axis, value / 100, e.currentTarget as HTMLInputElement);
  }

  function toggleUniform() {
    const next = !uniform;
    onuniform(next);
    // Linking makes the axes match the first one again, like a slicer's lock.
    if (next && scaled) onscale([scale[0], scale[0], scale[0]]);
  }

  function setHollowWall(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    const clamped = Number.isFinite(value) ? Math.min(HOLLOW_WALL.max, Math.max(HOLLOW_WALL.min, value)) : hollowWall;
    input.value = String(clamped);
    if (clamped !== hollowWall) onhollowwall(clamped);
  }

  /** An angle between -180° and 180°. */
  const wrap = (d: number) => {
    const w = ((((d + 180) % 360) + 360) % 360) - 180;
    return Math.round(w * 10) / 10;
  };

  function turn(axis: number, degrees: number) {
    onrotation(rotation.map((d, i) => (i === axis ? wrap(degrees) : d)) as [number, number, number]);
  }

  function setAngle(axis: number, e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    if (!Number.isFinite(value)) {
      input.value = String(rotation[axis]);
      return;
    }
    input.value = String(wrap(value));
    turn(axis, value);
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
  const pct = (f: number) => (f * 100).toFixed(1);
  /** mm³ as ml. */
  /** mm³ as ml, or as mm³ when too small to show in ml. */
  const volume = (v: number) => (v >= 100 ? `${ml(v)} ml` : `${v >= 1 ? v.toFixed(0) : v.toPrecision(1)} mm³`);
  const pickedCut = $derived(cut.cuts.find((c) => c.id === cut.picked) ?? null);
  const pickedIndex = $derived(cut.cuts.findIndex((c) => c.id === cut.picked));
  /** What the cuts did, in a few words, once cut. */
  const cutSummary = $derived.by(() => {
    const result = cut.result;
    if (!result || cut.stale) return [];
    const lines: string[] = [];
    // Outcomes come for the cuts ticked, in order.
    const numbers = cut.cuts.flatMap((c, i) => (c.off ? [] : [i + 1]));
    const idle = result.outcomes.flatMap((o, i) => (o.faces === 0 ? [numbers[i]] : []));
    if (idle.length > 0) {
      lines.push(
        `${idle.length === 1 ? 'Cut' : 'Cuts'} ${idle.join(', ')} ${idle.length === 1 ? 'cuts' : 'cut'} nothing: its disc must take in a whole loop of a part, and the part must come off.`,
      );
    }
    const sum = (key: keyof CutOutcome) => result.outcomes.reduce((n, o) => n + o[key], 0);
    if (sum('shrunk') > 0) lines.push(`${sum('shrunk')} ${sum('shrunk') === 1 ? 'connector was' : 'connectors were'} made smaller or shorter to fit.`);
    if (sum('skipped') > 0) lines.push(`${sum('skipped')} ${sum('skipped') === 1 ? 'face has' : 'faces have'} no room for a connector.`);
    if (result.holes > 0) lines.push(`${result.holes} drain ${result.holes === 1 ? 'hole' : 'holes'} could not be cut.`);
    return lines;
  });

  /** A number field's value within `range`, or `fallback`. */
  function within(e: Event, range: { min: number; max: number }, fallback: number) {
    const input = e.currentTarget as HTMLInputElement;
    const value = Number(input.value);
    const clamped = Number.isFinite(value) ? Math.min(range.max, Math.max(range.min, value)) : fallback;
    input.value = String(clamped);
    return clamped;
  }

  const ml = (v: number) => (v < 100_000 ? (v / 1000).toFixed(1) : Math.round(v / 1000).toLocaleString());
</script>

{#snippet cutSection()}
  {#if split !== 'none' && cut.result}
    <h4 class="parts-heading">Pieces ({cut.result.volumes.length})</h4>
    <ul class="cavities">
      {#each cut.result.volumes as volume, i (i)}
        <li class="part" onmouseenter={() => (pointed = i)} onmouseleave={() => (pointed = null)}>
          <span class="check">
            <span class="swatch" style:background={segmentColor(i)}></span>
            <span>Piece {i + 1}</span>
            <span class="amount">{ml(volume)} ml</span>
          </span>
          <button
            class="solo"
            class:on={splitSolo === i}
            onclick={() => onsplitsolo(splitSolo === i ? null : i)}
            title="Show this piece alone"
          >
            Solo
          </button>
        </li>
      {/each}
    </ul>
    {#each cutSummary as line (line)}
      <p class="note warn">{line}</p>
    {/each}
    {#if cut.stale}
      <p class="note warn">The cuts changed since: cut again to see them.</p>
    {/if}
    <button
      class="primary"
      onclick={() => onsplit(split === 'apart' ? 'together' : 'apart')}
      title={split === 'apart' ? 'Bring the pieces back together' : 'Move the pieces apart'}
    >
      {split === 'apart' ? 'Bring together' : 'Separate'}
    </button>
    {#if split === 'apart'}
      <label class="row" title="How far each piece moves out from the centre">
        <span>Separation</span>
        <span class="value">
          <input
            type="number"
            min="0"
            max={splitMax}
            step="1"
            value={splitDistance}
            onchange={(e) => onsplitdistance(Math.min(splitMax, Math.max(0, Number(e.currentTarget.value) || 0)))}
          />
          <span class="unit">mm</span>
        </span>
      </label>
      <input
        class="slider"
        type="range"
        min="0"
        max={splitMax}
        step="1"
        value={splitDistance}
        oninput={(e) => onsplitdistance(Number(e.currentTarget.value))}
        aria-label="Separation"
      />
    {/if}
    {#if splitSolo !== null}
      <button onclick={() => onsplitsolo(null)} title="Show every piece again">Show all</button>
    {/if}
    <button onclick={() => onsplit('none')} title="Back to the model whole, to move or add cuts">Edit cuts</button>
    <p class="note">Save writes the pieces, in one file or one file each.</p>
  {:else}
    <p class="note">
      Draw a line across the model where it should come apart: the plane through the line and your eye cuts what
      lies inside its disc.
    </p>
    <button
      class="primary"
      class:on={cut.drawing}
      aria-pressed={cut.drawing}
      onclick={() => cutActions.ondraw(!cut.drawing)}
      disabled={!canHollow}
      title="Left-drag a line right across a part of the model (Esc stops)"
    >
      {cut.drawing ? 'Drawing… (Esc stops)' : cut.cuts.length > 0 ? 'Draw another cut' : 'Draw a cut'}
    </button>
    {#if cut.drawing}
      <p class="note">Left-drag a line across a part · right-drag turns the model · middle-drag pans.</p>
    {/if}
    {#if cut.hint}
      <p class="note warn">{cut.hint}</p>
    {/if}
    {#if cut.cuts.length > 0}
      <h4 class="parts-heading">Cuts ({cut.cuts.length})</h4>
      <ul class="cavities">
        {#each cut.cuts as c, i (c.id)}
          <li class="part cut-item" class:picked={c.id === cut.picked} class:off={c.off}>
            <input
              type="checkbox"
              checked={!c.off}
              onchange={(e) => cutActions.onchange(c.id, { off: !e.currentTarget.checked })}
              title="Cut here (unticked, the cut is kept but left out)"
            />
            <button
              class="cut-name"
              onclick={() => cutActions.onpick(c.id === cut.picked ? null : c.id)}
              aria-pressed={c.id === cut.picked}
              title="Pick this cut to move it and set its connector"
            >
              Cut {i + 1}
              <span class="amount">
                {c.connector.shape === 'none'
                  ? 'no connector'
                  : c.connector.shape === 'magnet'
                    ? `magnet ${c.connector.diameter} mm`
                    : `${c.connector.shape} pin ${c.connector.diameter} mm`}
              </span>
            </button>
            <button class="solo" onclick={() => cutActions.ondelete(c.id)} title="Remove this cut (Delete)">×</button>
          </li>
        {/each}
      </ul>
      {#if pickedCut}
        {@const connector = pickedCut.connector}
        {@const id = pickedCut.id}
        <div class="heading parts-heading">
          <h4>Cut {pickedIndex + 1}</h4>
          <div class="segmented" role="group" aria-label="Arrows">
            <button
              class:on={cut.gizmo === 'move'}
              aria-pressed={cut.gizmo === 'move'}
              onclick={() => cutActions.ongizmo('move')}
              title="The arrows on the scene move the cut"
            >
              Move
            </button>
            <button
              class:on={cut.gizmo === 'turn'}
              aria-pressed={cut.gizmo === 'turn'}
              onclick={() => cutActions.ongizmo('turn')}
              title="The rings on the scene tilt the cut"
            >
              Tilt
            </button>
          </div>
        </div>
        <label class="row" title="Only the loops of the section inside this disc are cut">
          <span>Disc radius</span>
          <span class="value">
            <input
              type="number"
              min="1"
              max="1000"
              step="1"
              value={pickedCut.radius}
              onchange={(e) => cutActions.onchange(id, { radius: within(e, { min: 1, max: 1000 }, pickedCut.radius) })}
            />
            <span class="unit">mm</span>
          </span>
        </label>
        <label class="row">
          <span>Connector</span>
          <select
            value={connector.shape}
            onchange={(e) =>
              cutActions.onchange(id, {
                connector: { ...connector, shape: e.currentTarget.value as typeof connector.shape },
              })}
          >
            <option value="none">None</option>
            <option value="round">Round pin</option>
            <option value="square">Square pin</option>
            <option value="magnet">Magnet holes</option>
          </select>
        </label>
        {#if connector.shape !== 'none'}
          <label class="row" title={connector.shape === 'magnet' ? 'Width of the magnet' : 'Width of the pin'}>
            <span>Width</span>
            <span class="value">
              <input
                type="number"
                min={CUT_DIAMETER.min}
                max={CUT_DIAMETER.max}
                step="0.5"
                value={connector.diameter}
                onchange={(e) =>
                  cutActions.onchange(id, {
                    connector: { ...connector, diameter: within(e, CUT_DIAMETER, connector.diameter) },
                  })}
              />
              <span class="unit">mm</span>
            </span>
          </label>
          <label
            class="row"
            title={connector.shape === 'magnet'
              ? 'How thick the magnet is: each hole is as deep'
              : 'How far the pin goes into the other piece'}
          >
            <span>{connector.shape === 'magnet' ? 'Thickness' : 'Length'}</span>
            <span class="value">
              <input
                type="number"
                min={CUT_LENGTH.min}
                max={CUT_LENGTH.max}
                step="0.5"
                value={connector.length}
                onchange={(e) =>
                  cutActions.onchange(id, {
                    connector: { ...connector, length: within(e, CUT_LENGTH, connector.length) },
                  })}
              />
              <span class="unit">mm</span>
            </span>
          </label>
          <label
            class="check"
            title="Two on each face, as far apart as it allows, so the pieces cannot turn; one where there is no room for two"
          >
            <input
              type="checkbox"
              checked={connector.pair}
              onchange={(e) => cutActions.onchange(id, { connector: { ...connector, pair: e.currentTarget.checked } })}
            />
            <span>Two {connector.shape === 'magnet' ? 'magnets' : 'pins'}</span>
          </label>
          <div class="row" title="Where on the face it goes; by itself, the widest spot of the face">
            <span>Place</span>
            <span class="value">
              <button
                class:on={cut.placing}
                aria-pressed={cut.placing}
                onclick={() => cutActions.onplace(!cut.placing)}
                title="Click on the cut's disc where it should go (Esc stops)"
              >
                {cut.placing ? 'Click on the disc…' : connector.at ? 'Move' : 'Pick'}
              </button>
              {#if connector.at}
                <button onclick={() => cutActions.onchange(id, { connector: { ...connector, at: null } })} title="Back to the widest spot of the face">
                  Auto
                </button>
              {:else if !cut.placing}
                <span class="unit">widest spot</span>
              {/if}
            </span>
          </div>
          {#if connector.shape !== 'magnet'}
            <label class="row" title="The piece the pin stands on; the other gets the socket">
              <span>Pin on</span>
              <select
                value={connector.side}
                onchange={(e) =>
                  cutActions.onchange(id, {
                    connector: { ...connector, side: e.currentTarget.value as typeof connector.side },
                  })}
              >
                <option value="smaller">Smaller piece</option>
                <option value="front">Arrow side</option>
                <option value="back">Other side</option>
              </select>
            </label>
          {/if}
        {/if}
      {/if}
      <h4 class="parts-heading">Fit</h4>
      <div class="segmented" role="group" aria-label="Printer">
        <button
          class:on={cut.printer === 'resin'}
          aria-pressed={cut.printer === 'resin'}
          onclick={() => cutActions.onprinter('resin')}
          title="Clearance for resin printers"
        >
          Resin
        </button>
        <button
          class:on={cut.printer === 'fdm'}
          aria-pressed={cut.printer === 'fdm'}
          onclick={() => cutActions.onprinter('fdm')}
          title="Clearance for filament (FDM) printers"
        >
          FDM
        </button>
      </div>
      <label class="row" title="Room around a pin in its socket and a magnet in its hole">
        <span>Clearance</span>
        <span class="value">
          <input
            type="number"
            min={CUT_CLEARANCE.min}
            max={CUT_CLEARANCE.max}
            step="0.05"
            value={cut.clearance}
            onchange={(e) => cutActions.onclearance(within(e, CUT_CLEARANCE, cut.clearance))}
          />
          <span class="unit">mm</span>
        </span>
      </label>
      <label class="row" title="Material taken off between the two faces of each cut">
        <span>Gap</span>
        <span class="value">
          <input
            type="number"
            min={CUT_GAP.min}
            max={CUT_GAP.max}
            step="0.1"
            value={cut.gap}
            onchange={(e) => cutActions.ongap(within(e, CUT_GAP, cut.gap))}
          />
          <span class="unit">mm</span>
        </span>
      </label>
      <button
        class="primary"
        onclick={cutActions.onbuild}
        disabled={cut.busy || cut.cuts.every((c) => c.off)}
        title="Cut the model into pieces, with the connectors, as they would be saved"
      >
        {cut.busy ? 'Cutting…' : 'Cut into pieces'}
      </button>
      {#if cut.error}
        <p class="note error">{cut.error}</p>
      {/if}
      {#each cutSummary as line (line)}
        <p class="note warn">{line}</p>
      {/each}
    {/if}
  {/if}
{/snippet}

{#snippet lock(locked: boolean, onlock: (locked: boolean) => void, what: string)}
  <button
    class="lock"
    class:on={locked}
    onclick={() => onlock(!locked)}
    aria-pressed={locked}
    title={locked ? `The ${what} is locked: click to unlock` : `Lock the ${what}`}
  >
    <LockIcon {locked} size={14} />
  </button>
{/snippet}

{#snippet rotationSection()}
  <section>
    <div class="heading">
      <h4>Rotation</h4>
      <span class="actions">
        {#if rotation.some((d) => d !== 0) && !rotationLocked}
          <button class="reset" onclick={() => onrotation([0, 0, 0])} title="Back to how the file lies">Reset</button>
        {/if}
        {@render lock(rotationLocked, onrotationlock, 'rotation')}
      </span>
    </div>
    <div class="rotation">
      {#each AXES as axis, i (axis.name)}
        <b class="axis" style:color={axis.color}>{axis.name}</b>
        <button
          class="step"
          onclick={() => turn(i, rotation[i] - 90)}
          disabled={rotationLocked}
          title="Turn -90° about {axis.name}">−90</button
        >
        <input
          type="number"
          step="1"
          value={rotation[i]}
          disabled={rotationLocked}
          onchange={(e) => setAngle(i, e)}
          aria-label="{axis.name} angle in degrees"
        />
        <span class="unit">°</span>
        <button
          class="step"
          onclick={() => turn(i, rotation[i] + 90)}
          disabled={rotationLocked}
          title="Turn +90° about {axis.name}">+90</button
        >
      {/each}
    </div>
    <p class="note">
      {rotationLocked ? 'Locked: unlock to turn the model.' : 'Or drag a ring on the model to turn it about that axis.'}
    </p>
  </section>
{/snippet}

<div class="panel" style:width="{width}px">
  <!-- Drag to resize; double-click for the default width. -->
  <div
    class="resize"
    class:active={drag}
    onpointerdown={resizeStart}
    onpointermove={resizeMove}
    onpointerup={resizeEnd}
    onpointercancel={resizeEnd}
    ondblclick={() => onwidth(PANEL_WIDTH.default)}
    role="separator"
    aria-orientation="vertical"
    aria-label="Resize the panel"
    title="Drag to resize the panel"
  ></div>
  <aside class="info" aria-label="Model information">
    {#if tool === 'model'}
      <section>
        <div class="heading">
          <h4>Scale</h4>
          <span class="actions">
            {#if scaled && !scaleLocked}
              <button class="reset" onclick={() => onscale([1, 1, 1])} title="Back to the file's size">Reset</button>
            {/if}
            {@render lock(scaleLocked, onscalelock, 'scale')}
          </span>
        </div>
        <div class="scale">
          <span></span>
          <span class="col">Size (mm)</span>
          <span class="col">Ratio (%)</span>
          <span></span>
          {#each AXES as axis, i (axis.name)}
            <b class="axis" style:color={axis.color}>{axis.name}</b>
            <input
              type="number"
              min="0"
              step="0.1"
              data-kind="size"
              value={size ? mm(size[i] * scale[i]) : ''}
              disabled={!size || scaleLocked}
              onchange={(e) => setSize(i, e)}
              aria-label="{axis.name} size in mm"
            />
            <input
              type="number"
              min={RATIO.min * 100}
              max={RATIO.max * 100}
              step="1"
              data-kind="ratio"
              value={pct(scale[i])}
              disabled={!size || scaleLocked}
              onchange={(e) => setPercent(i, e)}
              aria-label="{axis.name} ratio in percent"
            />
            {#if i === 0}
              <button
                class="link"
                class:on={uniform}
                onclick={toggleUniform}
                disabled={scaleLocked}
                aria-pressed={uniform}
                title={uniform ? 'Proportions kept: every axis scales together' : 'Each axis scales on its own'}
              >
                <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                  {#if uniform}
                    <path
                      d="M6.5 9.5l3-3M7 4.5l1.2-1.2a2.5 2.5 0 013.5 3.5L10.5 8M9 11.5l-1.2 1.2a2.5 2.5 0 01-3.5-3.5L5.5 8"
                    />
                  {:else}
                    <path
                      d="M7 4.5l1.2-1.2a2.5 2.5 0 013.5 3.5L10.5 8M9 11.5l-1.2 1.2a2.5 2.5 0 01-3.5-3.5L5.5 8M3 3l2 2M13 13l-2-2"
                    />
                  {/if}
                </svg>
              </button>
            {/if}
          {/each}
        </div>
        <p class="note">
          {scaleLocked ? 'Locked: unlock to scale the model.' : 'Only the view changes; the file stays as it is.'}
        </p>
      </section>

      {@render rotationSection()}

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
    {:else if tool === 'thickness'}
      <section>
        <h4>Thickness</h4>
        <p class="note">
          How thick the model is under each point: the whole part where it is solid (an arm, a finger), the wall where
          it is hollow. Too thin, it breaks off or never forms in resin.
        </p>
        {#if largest !== null && largest < TINY}
          <p class="note warn">
            The model is only {mm(largest)} mm across, so everything in it is thin. It was likely saved without units
            (as ZBrush and Blender do): scale it to its print size in Model, then measure.
          </p>
        {/if}
        <label class="row" title="Walls thinner than this are marked in red; resin guides ask for 0.6 to 1 mm">
          <span>Thinnest wall</span>
          <span class="value">
            <input
              type="number"
              min={MIN_WALL.min}
              max={MIN_WALL.max}
              step="0.1"
              value={minWall}
              onchange={setMinWall}
            />
            <span class="unit">mm</span>
          </span>
        </label>
        <button
          class="primary"
          onclick={onthicknesscheck}
          disabled={thicknessBusy}
          title="Measure the wall under every part of the surface"
        >
          {thicknessBusy ? 'Measuring…' : thicknessResult && !thicknessStale ? 'Measure again' : 'Measure'}
        </button>
        {#if thicknessError}
          <p class="note error">{thicknessError}</p>
        {:else if thicknessResult}
          {#if thicknessStale}
            <p class="note warn">The model was scaled since: measure again.</p>
          {/if}
          <dl>
            <dt title="Share of the surface on walls thinner than {mm(minWall)} mm">Too thin</dt>
            <dd class:warn={thicknessResult.thin > 0}>
              {thicknessResult.thin > 0 && thicknessResult.thin < 0.001
                ? '< 0.1'
                : (thicknessResult.thin * 100).toFixed(1)}% of the surface
            </dd>
            <dt>Thinnest</dt>
            <dd class:warn={thicknessResult.thinnest !== null && thicknessResult.thinnest < minWall}>
              {thicknessResult.thinnest === null ? '–' : `${mm(thicknessResult.thinnest)} mm`}
            </dd>
          </dl>
          <div class="ramp" aria-hidden="true"></div>
          <div class="ramp-labels">
            <span>&lt; {mm(minWall)}</span>
            <span>{mm(minWall * 3)} mm +</span>
          </div>
          <p class="note">
            Red is too thin, then orange to green as walls get thicker{thicknessResult.unknown > 0
              ? '; grey where no wall was found (open surface)'
              : ''}. Measure points on it with the ruler on the scene.
          </p>
        {/if}
      </section>
    {:else if tool === 'repair'}
      <section>
        <h4>Repair</h4>
        {#if !repairResult}
          <p class="note">Looks for what slicers warn about: separate shells, holes, flipped and bad triangles.</p>
          <button
            class="primary"
            onclick={onrepaircheck}
            disabled={repairBusy}
            title="Check the model for shells, holes and bad triangles"
          >
            {repairBusy ? 'Checking…' : 'Check'}
          </button>
        {/if}
        {#if repairError}
          <p class="note error">{repairError}</p>
        {:else if repairResult}
          <dl>
            {#each repairProblems as problem (problem.label)}
              <dt title={problem.hint}>{problem.label}</dt>
              <dd class:warn={problem.count > 0}>{problem.count.toLocaleString()}</dd>
            {/each}
          </dl>
          {#if repairClean}
            <p class="note">No problems found: one closed shell, ready to slice.</p>
          {:else}
            {#if inverted}
              <p class="note warn">The model is inside out: its triangles face inwards.</p>
            {/if}
            {#if !repairFix}
              <button
                class="primary"
                onclick={onrepairfix}
                disabled={repairFixBusy}
                title="Show the model repaired: inner shells and specks removed, triangles turned, holes closed"
              >
                {repairFixBusy ? 'Repairing…' : 'Repair'}
              </button>
            {/if}
          {/if}
          {#if repairFixError}
            <p class="note error">{repairFixError}</p>
          {:else if repairFix}
            <div class="heading parts-heading">
              <h4>Repaired</h4>
              <button
                class="toggle"
                class:on={repairedShown}
                onclick={() => onrepairedshown(!repairedShown)}
                aria-pressed={repairedShown}
                title="Switch between the repaired model and the file's"
              >
                {repairedShown ? 'Show original' : 'Show repaired'}
              </button>
            </div>
            {#if repairFixed.length > 0}
              <dl>
                {#each repairFixed as row (row.label)}
                  <dt title={row.hint}>{row.label}</dt>
                  <dd>{row.count.toLocaleString()}</dd>
                {/each}
              </dl>
            {/if}
            {#if repairLeft.length === 0}
              <p class="note">Clean now: one closed shell, ready to slice.</p>
            {:else}
              <p class="note warn">
                Still left: {repairLeft.map((r) => `${r.count.toLocaleString()} ${r.label.toLowerCase()}`).join(', ')}.
              </p>
            {/if}
          {/if}
          {#if repairResult.shellCount > 1 && !(repairFix && repairedShown)}
            <h4 class="parts-heading">Shells ({repairResult.shellCount.toLocaleString()})</h4>
            <ul class="cavities" onmouseleave={() => onrepairhighlight(null)}>
              {#each repairResult.shells as shell, i (i)}
                <li class="part" onmouseenter={() => onrepairhighlight(i)}>
                  <span class="swatch" style:background={i === 0 ? 'var(--muted)' : segmentColor(i)}></span>
                  <span>Shell {i + 1}</span>
                  {#if shell.inside}
                    <span class="mark" title="Inside another shell: printed solid with it or trapped">inside</span>
                  {:else if shell.crossing}
                    <span class="mark" title="Crosses another shell: they overlap">crossing</span>
                  {/if}
                  {#if shell.openEdges > 0}
                    <span class="mark" title="{shell.openEdges} open edges: it does not close">open</span>
                  {/if}
                  {#if shell.inverted}
                    <span class="mark" title="Its triangles face inwards">inside out</span>
                  {/if}
                  <span class="amount" title="{shell.triangles.toLocaleString()} triangles">
                    {shell.openEdges > 0 ? `${shell.triangles.toLocaleString()} tri` : volume(shell.volume * scaleVolume)}
                  </span>
                </li>
              {/each}
            </ul>
            {#if repairResult.shellCount > repairResult.shells.length}
              <p class="note">And {(repairResult.shellCount - repairResult.shells.length).toLocaleString()} smaller ones.</p>
            {/if}
            <p class="note">Point at a shell to find it: the rest turns see-through.</p>
          {/if}
        {/if}
        <p class="note">Only the view changes; the file stays as it is.</p>
      </section>
    {:else if tool === 'hollow'}
      <section>
        <h4>Hollow</h4>
        <label class="row">
          <span>Mode</span>
          <select title="Inner: the walls grow inwards from the surface">
            <option>Inner</option>
          </select>
        </label>
        <label class="row">
          <span>Wall thickness</span>
          <span class="value">
            <input
              type="number"
              min={HOLLOW_WALL.min}
              max={HOLLOW_WALL.max}
              step="0.1"
              value={hollowWall}
              onchange={setHollowWall}
            />
            <span class="unit">mm</span>
          </span>
        </label>
        <button
          class="primary"
          onclick={onapply}
          disabled={!canHollow || hollowBusy || hollowApplied === hollowWall}
          title="Hollow the model with these walls"
        >
          {hollowBusy ? 'Hollowing…' : 'Apply'}
        </button>
        {#if hollowExisting && !hollowBusy}
          <p class="note">
            Already hollow: {hollowExisting.count}
            {hollowExisting.count === 1 ? 'cavity' : 'cavities'} saved by the app{hollowExisting.wall
              ? ` with ${hollowExisting.wall} mm walls`
              : ''}. Fill Cavity and Drill Holes work on {hollowExisting.count === 1 ? 'it' : 'them'}; Apply hollows the
            model anew.
          </p>
        {/if}
        {#if hollowError}
          <p class="note error">{hollowError}</p>
        {:else if hollowApplied !== null && hollowResult && !hollowBusy}
          {#if hollowResult.cavity > 0}
            <dl>
              <dt>Walls</dt>
              <dd>{hollowApplied} mm</dd>
              <dt>Volume</dt>
              <dd>{ml(hollowResult.volume)} ml</dd>
              <dt>Hollowed</dt>
              <dd>{ml(hollowResult.volume - openVolume)} ml</dd>
              <dt>Saved</dt>
              <dd>{Math.round((openVolume / hollowResult.volume) * 100)}%</dd>
            </dl>
            <p class="note">Move the layer slider to see the walls.</p>

            {#if openCavities.length > 0}
              <div class="heading cavities-heading">
                <h4>Cavities ({openCavities.length})</h4>
                <button
                  class="toggle"
                  class:on={showCavities}
                  onclick={() => oncavities(!showCavities)}
                  aria-pressed={showCavities}
                  title="See through the model to the cavities"
                >
                  {showCavities ? 'Hide' : 'Show'}
                </button>
              </div>
              <ul class="cavities">
                {#each openCavities as cavity (cavity.index)}
                  <li>
                    <span class="swatch" style:background={cavityColor(cavity.index)}></span>
                    <span>Cavity {cavity.index + 1}</span>
                    <span class="amount">{ml(cavity.volume)} ml</span>
                  </li>
                {/each}
              </ul>
              <p class="note">Each closed cavity traps liquid resin: it needs a drain hole to empty it.</p>
            {:else}
              <p class="note">Every cavity is filled: the model is solid again.</p>
            {/if}
          {:else}
            <p class="note">The walls fill the whole model: nothing to hollow.</p>
          {/if}
          <button onclick={onremove} title="Show the model solid again">Remove</button>
        {/if}
        <p class="note">Only the view changes; the file stays as it is.</p>
      </section>
    {:else if tool === 'segment'}
      <section>
        <h4>Segment <span class="beta" title="Beta: results may still look rough">beta</span></h4>
        <div class="segmented" role="group" aria-label="Segment">
          <button
            class:on={segmentMode === 'parts'}
            aria-pressed={segmentMode === 'parts'}
            onclick={() => onsegmentmode('parts')}
            title="Find the parts of the model by its thickness or its folds"
          >
            Find parts
          </button>
          <button
            class:on={segmentMode === 'cut'}
            aria-pressed={segmentMode === 'cut'}
            onclick={() => onsegmentmode('cut')}
            title="Cut the model with planes into pieces to print apart, with pins to join them"
          >
            Cut
          </button>
        </div>
        {#if segmentMode === 'cut'}
          {@render cutSection()}
        {:else}
        <label class="row" title="How readily it cuts, by thickness or at creases: higher gives more parts">
          <span>Sensitivity</span>
          <span class="value">
            <input
              type="number"
              min={SEGMENT_SENSITIVITY.min}
              max={SEGMENT_SENSITIVITY.max}
              step="5"
              value={segmentSensitivity}
              onchange={setSensitivity}
            />
            <span class="unit">%</span>
          </span>
        </label>
        <input
          class="slider"
          type="range"
          min={SEGMENT_SENSITIVITY.min}
          max={SEGMENT_SENSITIVITY.max}
          step="1"
          value={segmentSensitivity}
          oninput={setSensitivity}
          aria-label="Sensitivity"
        />
        <div class="ends"><span>Fewer parts</span><span>More parts</span></div>
        <label class="check" title="Cut where the surface folds inwards, like the base of a flame on a tail, instead of where the thickness changes">
          <input
            type="checkbox"
            checked={segmentCreases}
            onchange={(e) => onsegmentcreases(e.currentTarget.checked)}
          />
          <span>Cut at creases</span>
        </label>
        <label
          class="check"
          title="Each part one piece, and every two parts meeting along a single border, so each could be cut off along clean openings"
        >
          <input type="checkbox" checked={segmentClean} onchange={(e) => onsegmentclean(e.currentTarget.checked)} />
          <span>One border per contact</span>
        </label>
        <button
          class="primary"
          onclick={onsegment}
          disabled={!canHollow ||
            segmentBusy ||
            splitOn ||
            (segmentApplied?.sensitivity === segmentSensitivity / 100 &&
              segmentApplied.creases === segmentCreases &&
              segmentApplied.clean === segmentClean)}
          title="Split the model into parts where its thickness changes"
        >
          {segmentBusy ? 'Segmenting…' : 'Apply'}
        </button>
        {#if segmentError}
          <p class="note error">{segmentError}</p>
        {:else if segmentApplied !== null && segmentResult && !segmentBusy}
          <h4 class="parts-heading">Parts ({segmentParts.length})</h4>
          <ul class="cavities">
            {#each segmentParts as part (part.index)}
              <li
                class="part"
                class:off={ticked.length > 0 && !ticked.includes(part.index)}
                onmouseenter={() => (pointed = part.index)}
                onmouseleave={() => (pointed = null)}
              >
                <label class="check">
                  <input
                    type="checkbox"
                    checked={ticked.includes(part.index)}
                    onchange={(e) => tick(part.index, e.currentTarget.checked)}
                  />
                  <span class="swatch" style:background={segmentColor(part.index)}></span>
                  <span>Part {part.index + 1}</span>
                  <span class="amount">{ml(part.volume * scaleVolume)} ml</span>
                </label>
                {#if splitOn}
                  <button
                    class="solo"
                    class:on={splitSolo === part.index}
                    onclick={() => onsplitsolo(splitSolo === part.index ? null : part.index)}
                    title="Show this part alone"
                  >
                    Solo
                  </button>
                {/if}
              </li>
            {/each}
          </ul>
          <button
            class="primary"
            onclick={() => onmergeparts(ticked)}
            disabled={ticked.length < 2 || splitOn}
            title="Join the ticked parts into one, in the color of the largest"
          >
            Merge Selection{ticked.length >= 2 ? ` (${ticked.length})` : ''}
          </button>
          {#if segmentMerged}
            <button onclick={onunmerge} title="Undo the merges and show every part again">Restore parts</button>
          {/if}

          <div class="heading parts-heading">
            <h4>Split</h4>
            {#if splitOn}
              <button class="toggle" onclick={() => onsplit('none')} title="Make the model one piece again">
                Unsplit
              </button>
            {/if}
          </div>
          <button
            class="primary"
            onclick={() => onsplit(split === 'apart' ? 'together' : 'apart')}
            disabled={segmentParts.length < 2}
            title={split === 'apart'
              ? 'Bring the parts back together, still as separate objects'
              : 'Turn the parts into separate objects, cuts closed, and move them apart'}
          >
            {split === 'none' ? 'Split' : split === 'apart' ? 'Bring together' : 'Separate'}
          </button>
          <button
            onclick={onbordercuts}
            disabled={segmentParts.length < 2}
            title="A cut on a plane along each border between the parts, in the Cut mode, to give them connectors and save them as pieces"
          >
            Cut at the borders
          </button>
          {#if split === 'apart'}
            <label class="row" title="How far each part moves out from the centre">
              <span>Separation</span>
              <span class="value">
                <input
                  type="number"
                  min="0"
                  max={splitMax}
                  step="1"
                  value={splitDistance}
                  onchange={(e) => onsplitdistance(Math.min(splitMax, Math.max(0, Number(e.currentTarget.value) || 0)))}
                />
                <span class="unit">mm</span>
              </span>
            </label>
            <input
              class="slider"
              type="range"
              min="0"
              max={splitMax}
              step="1"
              value={splitDistance}
              oninput={(e) => onsplitdistance(Number(e.currentTarget.value))}
              aria-label="Separation"
            />
          {/if}
          {#if splitOn}
            {#if splitSolo !== null}
              <button onclick={() => onsplitsolo(null)} title="Show every part again">Show all</button>
            {/if}
            <p
              class="note"
              class:warn={splitError !== null || (splitOpen !== null && splitOpen.length > 0)}
            >
              {#if splitBusy}
                Closing the cuts…
              {:else if splitError !== null}
                Could not close the cuts: {splitError}
              {:else if splitOpen === null}
                Open cuts · preview only.
              {:else}
                {#if splitOpen.length === 0}
                  Every cut closed.
                {:else}
                  {splitOpen.length} {splitOpen.length === 1 ? 'cut' : 'cuts'} left open (between parts {splitOpen
                    .map(([a, b]) => `${a + 1}–${b + 1}`)
                    .join(', ')}): the model has a hole there.
                {/if}
                {#if splitMoved > 0}
                  {splitMoved} {splitMoved === 1 ? 'cut was' : 'cuts were'} moved onto a plane to close {splitMoved === 1
                    ? 'it'
                    : 'them'}.
                {/if}
                {#if splitCurved > 0}
                  {splitCurved} {splitCurved === 1 ? 'cut is' : 'cuts are'} capped curved.
                {/if}
                Preview only.
              {/if}
            </p>
          {/if}

          <div class="heading parts-heading">
            <h4>Paint</h4>
            <button
              class="toggle"
              class:on={painting}
              onclick={() => onpainting(!painting)}
              disabled={splitOn}
              aria-pressed={painting}
              title="Paint parts by hand with a brush on the model"
            >
              {painting ? 'Stop' : 'Paint'}
            </button>
          </div>
          <label class="row">
            <span>Paint with</span>
            <span class="value">
              <span class="swatch" style:background={segmentColor(brushPart)}></span>
              <select value={brushPart} onchange={(e) => onbrushpart(Number(e.currentTarget.value))}>
                {#each segmentParts as part (part.index)}
                  <option value={part.index}>Part {part.index + 1}</option>
                {/each}
                <option value={-1}>New part</option>
              </select>
            </span>
          </label>
          <label class="row" title="Radius of the brush">
            <span>Brush size</span>
            <span class="value">
              <input
                type="number"
                min={BRUSH_SIZE.min}
                max={BRUSH_SIZE.max}
                step="0.5"
                value={brushSize}
                onchange={setBrushSize}
              />
              <span class="unit">mm</span>
            </span>
          </label>
          <input
            class="slider"
            type="range"
            min={BRUSH_SIZE.min}
            max={BRUSH_SIZE.max}
            step="0.5"
            value={brushSize}
            oninput={setBrushSize}
            aria-label="Brush size"
          />
          {#if painting}
            <p class="note">Left-drag paints · right-drag turns the model · middle-drag pans.</p>
          {/if}
          <p class="note">
            {segmentApplied.creases
              ? 'Parts follow the folds of the surface, like a flame on a tail.'
              : 'Parts follow the changes of thickness, like a limb off a body.'} They have no names.
          </p>
          <button onclick={onunsegment} title="Show the model in one piece again">Remove</button>
        {/if}
        {/if}
        <p class="note">Only the view changes; the file stays as it is{segmentMode === 'cut' ? ' until the pieces are saved' : ''}.</p>
      </section>
    {:else if tool === 'drill'}
      <section>
        <h4>Drill Holes</h4>
        {#if hollowBusy}
          <p class="note">Hollowing…</p>
        {:else if openCavities.length === 0}
          <p class="note empty">
            {hollowApplied === null
              ? 'No cavities to drain. Hollow the model first.'
              : 'No cavities left: nothing to drain.'}
          </p>
        {:else}
          <label class="row">
            <span>Diameter</span>
            <span class="value">
              <input
                type="number"
                min={DRILL_DIAMETER.min}
                max={DRILL_DIAMETER.max}
                step="0.1"
                value={drillDiameter}
                onchange={setDrillDiameter}
              />
              <span class="unit">mm</span>
            </span>
          </label>
          <p class="note">Click the model to drill a hole straight in; dragging still turns it.</p>
          {#if holes.length > 0}
            <div class="heading cavities-heading">
              <h4>Holes ({holes.length})</h4>
              <button class="toggle" onclick={onclearholes} title="Remove every hole">Clear</button>
            </div>
            <ul class="cavities" onmouseleave={() => onholehighlight(null)}>
              {#each holes as hole, i (i)}
                {@const draining = hole.cavity !== null && !filled.includes(hole.cavity)}
                <li class="part" onmouseenter={() => onholehighlight(i)}>
                  <span
                    class="swatch round"
                    style:background={draining ? cavityColor(hole.cavity!) : 'var(--danger)'}
                  ></span>
                  <span>Hole {i + 1}</span>
                  <span class="amount" class:warn={!draining}>
                    {draining ? `Cavity ${hole.cavity! + 1}` : 'no cavity'}
                  </span>
                  <button class="solo" onclick={() => onremovehole(i)} title="Remove this hole">×</button>
                </li>
              {/each}
            </ul>
            <button
              class:primary={!holesCut}
              onclick={() => onholescut(!holesCut)}
              title={holesCut ? 'Mark the holes again instead of cutting them' : 'Cut the holes through the model on screen'}
            >
              {holesCut ? 'Remove' : 'Apply'}
            </button>
            {#if holesCut && holes.length > MAX_CUT_HOLES}
              <p class="note warn">Only the first {MAX_CUT_HOLES} holes are cut; the rest stay marked.</p>
            {/if}
          {/if}
          <div class="heading cavities-heading">
            <h4>Cavities ({openCavities.length})</h4>
            <button
              class="toggle"
              class:on={showCavities}
              onclick={() => oncavities(!showCavities)}
              aria-pressed={showCavities}
              title="See through the model to the cavities"
            >
              {showCavities ? 'Hide' : 'Show'}
            </button>
          </div>
          <ul class="cavities">
            {#each openCavities as cavity (cavity.index)}
              {@const count = drains.get(cavity.index) ?? 0}
              <li>
                <span class="swatch" style:background={cavityColor(cavity.index)}></span>
                <span>Cavity {cavity.index + 1}</span>
                <span class="amount" class:warn={count === 0}>
                  {count === 0 ? 'no hole' : `${count} ${count === 1 ? 'hole' : 'holes'}`}
                </span>
              </li>
            {/each}
          </ul>
          <div class="heading cavities-heading">
            <h4>Pooling</h4>
            {#if poolDeepest}
              <button
                class="toggle"
                class:on={poolingShown}
                onclick={() => onpoolingshown(!poolingShown)}
                aria-pressed={poolingShown}
                title="Paint where liquid stays on the cavity walls"
              >
                {poolingShown ? 'Hide' : 'Show'}
              </button>
            {/if}
          </div>
          <p class="note">
            {poolView === 'impact'
              ? 'Where a hole would let out the most liquid, with the model turned as now and the holes drilled: red drains the most, green nothing.'
              : 'Where liquid left in the cavities would stand, with the model turned as now and draining through the holes: green runs dry, yellow to magenta pools deeper.'}
          </p>
          {#if poolDeepest}
            <div class="segmented" role="group" aria-label="Heat map">
              <button
                class:on={poolView === 'impact'}
                aria-pressed={poolView === 'impact'}
                onclick={() => onpoolview('impact')}
                title="Red where a hole would let out the most liquid"
              >
                Best spots
              </button>
              <button
                class:on={poolView === 'depth'}
                aria-pressed={poolView === 'depth'}
                onclick={() => onpoolview('depth')}
                title="How deep liquid stands on the walls"
              >
                Depth
              </button>
            </div>
          {/if}
          <button
            class="primary"
            onclick={onfindpools}
            disabled={poolingBusy}
            title="Work out where liquid pools with this turn and these holes"
          >
            {poolingBusy ? 'Finding pools…' : poolDeepest && !poolStale ? 'Find pools again' : 'Find pools'}
          </button>
          {#if poolDeepest && poolStale}
            <p class="note warn">The model was turned or the holes changed since: find pools again.</p>
          {:else if poolDeepest}
            {#if poolSpots.length > 0}
              <ul class="cavities">
                {#each poolSpots as spot, i (i)}
                  <li>
                    <span class="swatch round" style:background="#ff1aa8"></span>
                    <span title="{mm(spot.depth)} mm deep">Pool {i + 1}</span>
                    <span class="amount" title="Liquid a hole at its bottom lets out">{volume(spot.volume)}</span>
                    <button
                      class="solo"
                      onclick={() => ondrillspot(spot)}
                      title="Drill a hole from the nearest point of the surface to the bottom of this pool"
                    >
                      Drill here
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}
            <ul class="cavities">
              {#each openCavities as cavity (cavity.index)}
                {@const deep = poolDeepest[cavity.index] ?? 0}
                <li>
                  <span class="swatch" style:background={cavityColor(cavity.index)}></span>
                  <span>Cavity {cavity.index + 1}</span>
                  <span class="amount" class:warn={deep >= 0.1}>
                    {deep < 0.1 ? 'drains' : `pools ${mm(deep)} mm deep`}
                  </span>
                </li>
              {/each}
            </ul>
          {/if}
          <p class="note" class:warn={undrained > 0}>
            {undrained > 0
              ? `${undrained} ${undrained === 1 ? 'cavity has' : 'cavities have'} no hole: resin stays trapped.`
              : 'Every cavity drains.'} Two holes per cavity let air in as the resin drains.
          </p>
        {/if}
        <p class="note">Only the view changes; the file stays as it is.</p>
      </section>

      {@render rotationSection()}
    {:else if tool === 'orient'}
      <section>
        <h4>Orient <span class="beta" title="Beta: a guide from general rules, not a print simulation">beta</span></h4>
        <p class="note">
          Rates every way to lay the model for resin printing: area needing supports, islands, suction cups, flat
          areas towards the plate and height.
        </p>
        <button class="primary" onclick={onorientanalyze} disabled={orientBusy} title="Rate every way to lay the model">
          {orientBusy ? 'Analyzing…' : orientSurvey && !orientStale ? 'Analyze again' : 'Analyze'}
        </button>
        {#if orientError}
          <p class="note error">{orientError}</p>
        {:else if orientSurvey}
          {#if orientStale}
            <p class="note warn">The model was scaled since: analyze again.</p>
          {/if}
          <div class="heading cavities-heading">
            <h4>Now</h4>
            {#if orientNow}
              {@const v = verdict(orientNow.score)}
              <b style:color={v.color}>{v.word}</b>
            {/if}
          </div>
          {#if orientNow}
            <p class="note">Better than {Math.round(better(orientNow.score, orientSurvey) * 100)}% of the ways to lay it.</p>
            <dl>
              <dt title="Faces towards the plate at less than about 45° from flat">Needs supports</dt>
              <dd>{Math.round(orientNow.parts.overhang * 100)}% of the surface</dd>
              <dt title="Points lower than everything around them: they start printing in mid resin">Islands</dt>
              <dd class:warn={orientNow.parts.islands > 1}>{orientNow.parts.islands}</dd>
              <dt title="Hollows opening towards the plate: they seal and pull on each peel">Suction cups</dt>
              <dd class:warn={orientNow.parts.cups > 1}>{orientNow.parts.cups > 1 ? volume(orientNow.parts.cups) : 'none'}</dd>
              <dt title="Area lying flat towards the plate: one large layer that peels hard">Flat to the plate</dt>
              <dd>{Math.round(orientNow.parts.flat * 100)}%</dd>
              <dt>Height</dt>
              <dd>{mm(orientNow.parts.height)} mm</dd>
            </dl>
          {:else}
            <p class="note">Measuring…</p>
          {/if}
          <h4 class="parts-heading">Best ways to lay it</h4>
          <ul class="cavities">
            {#each orientBest as i, rank (i)}
              {@const v = verdict(orientSurvey.scores[i])}
              {@const p = orientSurvey.parts[i]}
              <li>
                <span class="swatch round" style:background={v.color}></span>
                <span title="{Math.round(p.overhang * 100)}% supports, {p.islands} islands, {mm(p.height)} mm high">
                  Option {rank + 1}
                </span>
                <span class="amount">{Math.round(p.overhang * 100)}% · {p.islands} isl.</span>
                <button
                  class="solo"
                  onclick={() => onorientapply(down(orientSurvey, i))}
                  disabled={rotationLocked}
                  title={rotationLocked ? 'Unlock the rotation to lay the model this way' : 'Lay the model this way'}
                >
                  Apply
                </button>
              </li>
            {/each}
          </ul>
          <div class="heading cavities-heading">
            <h4>Show</h4>
          </div>
          <div class="segmented" role="group" aria-label="Show">
            <button class:on={showOrientSphere} aria-pressed={showOrientSphere} onclick={() => onorientsphere(!showOrientSphere)}>
              Sphere
            </button>
            <button class:on={showOrientMap} aria-pressed={showOrientMap} onclick={() => onorientmap(!showOrientMap)}>
              Model map
            </button>
          </div>
          <p class="note">
            The sphere around the model shows how each side does facing the plate: green good, red bad. Click it to lay
            that side down. On the model, green to red needs supports more, red spots are islands and purple suction
            cups.
          </p>
        {/if}
        <p class="note">Only the view changes; the file stays as it is.</p>
      </section>

      {@render rotationSection()}
    {:else}
      <section>
        <h4>Fill Cavity</h4>
        {#if hollowBusy}
          <p class="note">Hollowing…</p>
        {:else if openCavities.length === 0}
          <p class="note empty">
            {hollowApplied === null
              ? 'No cavities: nothing to fill. Hollow the model first.'
              : 'No cavities left: nothing to fill.'}
          </p>
        {:else}
          <label class="check all">
            <input
              type="checkbox"
              checked={checked.length === openCavities.length}
              indeterminate={checked.length > 0 && checked.length < openCavities.length}
              onchange={(e) => (checked = e.currentTarget.checked ? openCavities.map((c) => c.index) : [])}
            />
            <span>All cavities</span>
          </label>
          <ul class="cavities">
            {#each openCavities as cavity (cavity.index)}
              <li class:off={!checked.includes(cavity.index)}>
                <label class="check">
                  <input
                    type="checkbox"
                    checked={checked.includes(cavity.index)}
                    onchange={(e) => toggleChecked(cavity.index, e.currentTarget.checked)}
                  />
                  <span class="swatch" style:background={cavityColor(cavity.index)}></span>
                  <span>Cavity {cavity.index + 1}</span>
                  <span class="amount">{ml(cavity.volume)} ml</span>
                </label>
              </li>
            {/each}
          </ul>
          <button
            class="primary"
            onclick={() => onfill(checked)}
            disabled={checked.length === 0}
            title="Make the ticked cavities solid again"
          >
            Fill{checked.length > 0 ? ` (${checked.length})` : ''}
          </button>
        {/if}
        {#if filled.length > 0}
          <p class="note">{filled.length} {filled.length === 1 ? 'cavity' : 'cavities'} filled.</p>
          <button onclick={onunfill} title="Hollow the filled cavities again">Restore filled</button>
        {/if}
        <p class="note">Only the view changes; the file stays as it is.</p>
      </section>
    {/if}
  </aside>
</div>

<style>
  .panel {
    position: relative;
    flex: none;
    display: flex;
  }

  .resize {
    position: absolute;
    top: 0;
    bottom: 0;
    left: -3px;
    width: 6px;
    z-index: 1;
    cursor: ew-resize;
    touch-action: none;
  }

  .resize:hover,
  .resize.active {
    background: color-mix(in srgb, var(--accent) 45%, transparent);
  }

  .info {
    flex: 1;
    min-width: 0;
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

  .heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 20px;
  }

  h4 {
    margin: 0;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
  }

  .beta {
    margin-left: 4px;
    padding: 0 3px;
    border: 1px solid currentColor;
    border-radius: 3px;
    font-size: 8px;
    font-weight: 600;
    letter-spacing: 0.06em;
    vertical-align: 1px;
    opacity: 0.8;
  }

  .reset {
    padding: 0 6px;
    font-size: 11px;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .lock {
    display: flex;
    padding: 1px 3px;
    border-color: transparent;
    background: none;
    color: var(--muted);
  }

  .lock.on {
    color: var(--accent);
  }

  .scale {
    display: grid;
    grid-template-columns: 12px 1fr 1fr 18px;
    align-items: center;
    gap: 4px 6px;
  }

  .col {
    font-size: 11px;
    color: var(--muted);
    text-align: right;
  }

  .axis {
    font-weight: 600;
  }

  .scale input {
    width: 100%;
    min-width: 0;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  /* The chain spans the three rows, like a slicer's proportion lock. */
  .link {
    grid-column: 4;
    grid-row: 2 / span 3;
    align-self: stretch;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    border-color: transparent;
    background: none;
    color: var(--muted);
  }

  .link.on {
    color: var(--accent);
  }

  .link svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.4;
    stroke-linecap: round;
  }

  .row {
    display: grid;
    grid-template-columns: 1fr 50%;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }

  .row select {
    width: 100%;
    min-width: 0;
  }

  .primary {
    border-color: var(--accent);
    color: var(--accent);
    font-weight: 600;
  }

  .rotation {
    display: grid;
    grid-template-columns: 12px auto 1fr 10px auto;
    align-items: center;
    gap: 4px 6px;
  }

  .rotation input {
    width: 100%;
    min-width: 0;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .step {
    padding: 0 6px;
    font-size: 11px;
  }

  .slider {
    width: 100%;
    margin: 0;
  }

  .ends {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    color: var(--muted);
  }

  .parts-heading {
    margin-top: 6px;
  }

  .cavities-heading {
    margin-top: 6px;
  }

  .toggle {
    padding: 0 8px;
    font-size: 11px;
  }

  .toggle.on {
    border-color: var(--accent);
    color: var(--accent);
  }

  .cavities {
    display: flex;
    flex-direction: column;
    gap: 3px;
    max-height: 180px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .cavities li {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    cursor: pointer;
  }

  .check input {
    margin: 0;
  }

  /* Left out of the fill, as in the scene. */
  .cavities li.off {
    opacity: 0.5;
  }

  .check.all {
    color: var(--muted);
  }

  .empty {
    padding: 8px;
    border: 1px dashed var(--border);
    border-radius: 6px;
  }

  .ramp {
    height: 8px;
    border-radius: 4px;
    background: linear-gradient(to right, #d4002a 0 12%, #ff8c1a 12%, #ffd60a, #b8e04a, #2fbf71);
  }

  .ramp-labels {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    color: var(--muted);
  }

  .swatch {
    width: 10px;
    height: 10px;
    flex: none;
    border-radius: 2px;
  }

  .segmented {
    display: flex;
  }

  .segmented button {
    flex: 1;
    padding: 2px 6px;
    font-size: 11px;
  }

  .segmented button:first-child {
    border-radius: 6px 0 0 6px;
  }

  .segmented button:last-child {
    border-radius: 0 6px 6px 0;
    margin-left: -1px;
  }

  .segmented button:not(:first-child):not(:last-child) {
    border-radius: 0;
    margin-left: -1px;
  }

  .cut-item {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .cut-name {
    flex: 1;
    display: flex;
    justify-content: space-between;
    gap: 6px;
    padding: 1px 6px;
    border-color: transparent;
    background: none;
    text-align: left;
  }

  .cut-item.picked .cut-name {
    border-color: var(--accent);
    color: var(--accent);
  }

  .segmented button.on {
    border-color: var(--accent);
    color: var(--accent);
    position: relative;
  }

  .swatch.round {
    border-radius: 50%;
  }

  .part {
    margin: 0 -4px;
    padding: 0 4px;
    border-radius: 4px;
    cursor: default;
  }

  .solo {
    flex: none;
    padding: 0 6px;
    font-size: 11px;
  }

  .solo.on {
    border-color: var(--accent);
    color: var(--accent);
  }

  .warn {
    color: #d9a240;
  }

  .mark {
    padding: 0 4px;
    border-radius: 3px;
    font-size: 10px;
    color: #d9a240;
    background: color-mix(in srgb, #d9a240 14%, transparent);
  }

  .part:hover {
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }

  .amount {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
  }

  .primary:disabled {
    opacity: 0.45;
  }

  .error {
    color: var(--danger);
    overflow-wrap: anywhere;
  }

  .note {
    margin: 0;
    font-size: 11px;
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
