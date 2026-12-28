<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import {
    groupParts,
    hollowUrl,
    imageUrl,
    meshUrl,
    repairFixUrl,
    cavitiesUrl,
    cutUrl,
    orientMapUrl,
    orientUrl,
    repairUrl,
    saveModel,
    saveParts,
    segmentUrl,
    segmentVolumesUrl,
    splitUrl,
    thicknessUrl,
    thumbUrl,
  } from '../lib/api';
  import { displayName } from '../lib/format';
  import { modKey } from '../lib/platform';
  import { groupColor, partColor } from '../lib/groups';
  import type {
    CutOutcome,
    CutPlan,
    GroupInfo,
    HollowResult,
    ModelSummary,
    PlaneCut,
    RepairFix,
    RepairResult,
    SegmentResult,
    SaveEdits,
    SegmentSettings,
    Tag,
  } from '../lib/types';
  import { loadViewerSettings, MEASURE_RADIUS, PRINTER_CLEARANCE, saveViewerSettings } from '../lib/viewerSettings';
  import LayerSlider from './LayerSlider.svelte';
  import QuickTools from './QuickTools.svelte';
  import TagChips from './TagChips.svelte';
  import ViewerPanel from './ViewerPanel.svelte';
  import SaveDialog from './SaveDialog.svelte';
  import ViewerTools, { type Tool } from './ViewerTools.svelte';
  import { decode, loadMesh, type MeshData } from '../viewer/meshData';
  import {
    MAX_CUT_HOLES,
    ModelScene,
    type AxisView,
    turnFacingDown,
    type Hole,
    type KnifeCut,
    type Measure,
  } from '../viewer/scene';
  import { rate, readSurvey, type OrientParts, type Survey } from '../viewer/orient';
  import type { PoolSpot } from '../viewer/pooling';

  interface Props {
    model: ModelSummary;
    tags: Tag[];
    /** Pick guide images for the group, starting in the folder of `near`. */
    onaddimages: (group: GroupInfo, near: ModelSummary) => Promise<void>;
    onremoveimage: (group: GroupInfo, name: string) => Promise<void>;
    /** Pick guide images for one model; resolves to the stored names added. */
    onaddmodelimages: (model: ModelSummary) => Promise<string[]>;
    onremovemodelimage: (model: ModelSummary, name: string) => Promise<void>;
    onclose: () => void;
  }

  let { model, tags, onaddimages, onremoveimage, onaddmodelimages, onremovemodelimage, onclose }: Props =
    $props();

  const tagsById = $derived(new Map(tags.map((t) => [t.id, t])));

  let canvas: HTMLCanvasElement;
  let scene = $state.raw<ModelScene | null>(null);
  /** The part on screen; arrows move through the rest of its group. */
  let current = $state.raw(untrack(() => model));
  /** Every part of the group on disk, by name; empty for an ungrouped model. */
  let parts = $state.raw<ModelSummary[]>([]);
  /** All parts at once, each in its own color. */
  let together = $state(false);
  let meshes = $state.raw<MeshData[]>([]);
  /** Fraction loaded, or null while the size is unknown (e.g. Rust still parsing). */
  let progress = $state<number | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);
  /** Own guide images changed here, by model id; newer than the copies in `parts`. */
  let edited = $state.raw(new Map<number, string[]>());
  /** Index in `guides` of the guide image shown full size. */
  let zoomed = $state<number | null>(null);
  /** Bumped to reload the parts after the group changes. */
  let reload = $state(0);
  /** Supports stored in ChiTuBox projects; kept while moving between parts. */
  let showSupports = $state(true);
  let settings = $state.raw(loadViewerSettings());
  /** Height of the model on the bed, in mm, as placed by the scene. */
  let modelHeight = $state(0);
  /** Layer at the top of the layer preview; null shows the whole model. */
  let layer = $state<number | null>(null);
  /** Scale preview per axis, 1 being the file's size; the file is never changed. */
  let scale = $state.raw([1, 1, 1]);
  /** Scaling one axis scales the others alike. */
  let uniform = $state(true);
  /** Turn of the model on screen, in degrees about X, Y and Z; the file is never changed. */
  let rotation = $state.raw<[number, number, number]>([0, 0, 0]);
  /** Locks keep the user from scaling or turning the model until unlocked; each model starts unlocked. */
  let scaleLocked = $state(false);
  let rotationLocked = $state(false);
  /** Action picked on the scene; the side panel shows its settings. */
  let tool = $state<Tool>('model');
  /** Wall thickness of the hollowing preview applied, or null while solid; the file is never changed. */
  let hollowApplied = $state<number | null>(null);
  let hollowBusy = $state(false);
  let hollowError = $state<string | null>(null);
  /** Volumes of the last hollowing, in mm³. */
  let hollowResult = $state.raw<HollowResult | null>(null);
  /** The model see-through with its cavities in color, while the Hollow action is picked. */
  let showCavities = $state(true);
  /** Cavities of the hollowing filled back to solid, by index. */
  let filled = $state.raw<number[]>([]);
  /**
   * Cavities the app hollowed out of the model when it saved it, from the notes
   * beside it: runs of the model's triangles. Shown as the hollowing until one is applied.
   */
  let existing = $state.raw<{ cavities: { volume: number; start: number; count: number }[]; wall: number | null } | null>(
    null,
  );
  /**
   * The Orient action: how each side of the model would do facing the plate, worked
   * out on request at the scale of that moment (`orientFor`), and how the side facing
   * it now does, with its map on the model.
   */
  let orientSurvey = $state.raw<(Survey & { for: string }) | null>(null);
  let orientBusy = $state(false);
  let orientError = $state<string | null>(null);
  let orientNow = $state.raw<{ parts: OrientParts; score: number } | null>(null);
  let orientMarks = $state.raw<Uint8Array | null>(null);
  let showOrientSphere = $state(true);
  let showOrientMap = $state(true);
  const orientFor = $derived(JSON.stringify(scale));
  /** The dialog asking how to save the changes is open. */
  let saving = $state(false);
  /** Holes drilled in the view to drain the cavities, and the one pointed at in the panel. */
  let holes = $state.raw<Hole[]>([]);
  let pointedHole = $state<number | null>(null);
  /** The holes cut through the model on screen (Apply), rather than only marked. */
  let holesCut = $state(false);
  /**
   * Where liquid would pool in the cavities, worked out on request for the turn and
   * holes of that moment (`poolingFor`), and whether its heat map shows.
   */
  let pooling = $state.raw<
    { depths: Float32Array; impact: Float32Array; deepest: number[]; spots: PoolSpot[]; for: string } | null
  >(null);
  /** The heat map shows how deep liquid stands, or where a hole would let out the most. */
  let poolView = $state<'depth' | 'impact'>('impact');
  let poolingShown = $state(true);
  let poolingBusy = $state(false);
  const poolingFor = $derived(JSON.stringify([rotation, scale, holes.map((h) => h.at), filled]));
  /** Cavities ticked in the Fill Cavity action. */
  let selected = $state.raw<number[]>([]);
  /** Sensitivity of the segmentation applied, from 0 to 1, or null while whole; the file is never changed. */
  let segmentApplied = $state.raw<SegmentSettings | null>(null);
  let segmentBusy = $state(false);
  let segmentError = $state<string | null>(null);
  let segmentResult = $state.raw<SegmentResult | null>(null);
  /** The part each part of the segmentation was merged into in the panel (itself when not). */
  let segmentMerges = $state.raw<number[]>([]);
  /**
   * The segment parts as objects of their own: `apart` (moved out by
   * `splitDistance`) or `together` (back in place, still separate objects); `none`
   * keeps the model one piece. The one shown alone is `splitSolo`.
   */
  let split = $state<'none' | 'apart' | 'together'>('none');
  const splitOn = $derived(split !== 'none');
  let splitDistance = $state(0);
  let splitSolo = $state<number | null>(null);
  /** Closing the cuts in Rust, and the pairs of parts whose cut stayed open. */
  let splitBusy = $state(false);
  let splitOpen = $state.raw<[number, number][] | null>(null);
  /** Cuts moved onto a plane and cuts capped as they bend, to close them; why closing failed. */
  let splitMoved = $state(0);
  let splitCurved = $state(0);
  let splitError = $state<string | null>(null);
  /** The check of the Repair action, asked for in its panel; run once per model. */
  let repairWanted = $state(false);
  let repairResult = $state.raw<RepairResult | null>(null);
  let repairBusy = $state(false);
  let repairError = $state<string | null>(null);
  /** The model repaired for the view, asked for after the check, and whether it shows instead of the file's. */
  let repairFixWanted = $state(false);
  let repairFix = $state.raw<RepairFix | null>(null);
  let repairFixBusy = $state(false);
  let repairFixError = $state<string | null>(null);
  let repairedShown = $state(true);
  /** The Segment action finds parts by itself (`parts`) or cuts the model with planes (`cut`). */
  let segmentMode = $state<'parts' | 'cut'>('parts');
  /** Planes of the Cut mode, in the file's coordinates; the one picked has arrows on the scene. */
  let cuts = $state.raw<PlaneCut[]>([]);
  let pickedCut = $state<number | null>(null);
  let nextCut = 1;
  /** Drawing a cut with a line across the model, and why the last line made none. */
  let drawingCut = $state(false);
  /** Putting the picked cut's pin where the next click on its disc is. */
  let placingPin = $state(false);
  let cutHint = $state<string | null>(null);
  let cutGizmo = $state<'move' | 'turn'>('move');
  /** The pieces as Rust last cut them, for the plan of that moment (`for`). */
  let cutResult = $state.raw<{
    pieces: Float32Array[];
    volumes: number[];
    outcomes: CutOutcome[];
    holes: number;
    for: string;
  } | null>(null);
  let cutBusy = $state(false);
  let cutError = $state<string | null>(null);
  /** Painting the segment parts with the brush, and the part it paints. */
  let painting = $state(false);
  let brushPart = $state(0);
  /** The parts as merged: each named by its first (largest) part, volumes added up. */
  const segmentParts = $derived.by(() => {
    const parts = segmentResult?.parts ?? [];
    const merged = new Map<number, { index: number; volume: number; triangles: number }>();
    parts.forEach((part, i) => {
      // Parts painted over entirely are gone, unless about to be painted.
      if (part.triangles === 0 && i !== brushPart) return;
      const into = segmentMerges[i] ?? i;
      const entry = merged.get(into) ?? { index: into, volume: 0, triangles: 0 };
      entry.volume += part.volume;
      entry.triangles += part.triangles;
      merged.set(into, entry);
    });
    return [...merged.values()].sort((a, b) => a.index - b.index);
  });
  const hollowWall = $derived(settings.hollowWall);

  /**
   * The Thickness action: the wall under each triangle, measured on request at the
   * scale of that moment (`for`); with the triangles ordered by wall and their area
   * added up in that order, to tell quickly how much is under any thickness.
   */
  let thickness = $state.raw<{
    walls: Float32Array;
    order: Uint32Array;
    area: Float64Array;
    unknown: number;
    for: string;
  } | null>(null);
  let thicknessBusy = $state(false);
  let thicknessError = $state<string | null>(null);
  const scaleKey = $derived(JSON.stringify(scale));
  const thicknessResult = $derived.by(() => {
    if (!thickness) return null;
    const { walls, order, area } = thickness;
    const total = area.length > 0 ? area[area.length - 1] : 0;
    if (total <= 0) return { thin: 0, thinnest: null, unknown: thickness.unknown };
    // Ordered by wall: the first `under` are thinner than the minimum.
    let [lo, hi] = [0, order.length];
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (walls[order[mid]] < settings.minWall) lo = mid + 1;
      else hi = mid;
    }
    const thin = lo > 0 ? area[lo - 1] / total : 0;
    // The thinnest wall, leaving out specks: the first past a thousandth of the surface.
    let at = 0;
    while (at < order.length - 1 && area[at] < total * 0.001) at++;
    return { thin, thinnest: walls[order[at]], unknown: thickness.unknown };
  });

  /** Measuring with the ruler, and what was measured. */
  let measuring = $state(false);
  let measured = $state.raw<Measure | null>(null);
  /** The axis the camera looks straight along (null once turned by hand), and whether the view is flat (2D). */
  let axisView = $state<AxisView | null>(null);
  let flat = $state(false);

  /** Along an axis from its positive side, or from the other side when already there. */
  function lookAlong(axis: 'x' | 'y' | 'z') {
    const [plus, minus]: [AxisView, AxisView] =
      axis === 'z' ? ['top', 'bottom'] : axis === 'y' ? ['front', 'back'] : ['right', 'left'];
    scene?.viewAlong(axisView === plus ? minus : plus);
  }

  /** The ruler draws a circle, to see what fits in an area. */
  let measureCircle = $state(false);

  /** The viewer's changes that undo and redo step through. */
  interface Edit {
    scale: number[];
    rotation: [number, number, number];
    hollowApplied: number | null;
    filled: number[];
    holes: Hole[];
    holesCut: boolean;
    repairedShown: boolean;
    cuts: PlaneCut[];
  }
  let undoStack = $state.raw<Edit[]>([]);
  let redoStack = $state.raw<Edit[]>([]);
  /** Cavities, holes and cut to bring back once the hollowing being worked out is ready. */
  let pendingEdit: Edit | null = null;
  const UNDO_LIMIT = 100;

  const group = $derived(current.group);
  const grouped = $derived(group !== null && parts.length > 1);
  // Parts are reloaded after an image change; `current` may be an older copy.
  const fresh = $derived(parts.find((p) => p.id === current.id) ?? current);
  const groupImages = $derived(fresh.group?.images ?? []);
  const ownImages = $derived(edited.get(current.id) ?? fresh.images);
  /** Every guide image on screen, the group's first; zooming steps through all. */
  const guides = $derived([...(grouped ? groupImages : []), ...(together ? [] : ownImages)]);
  /** Guide images show beside the scene; the group's parts sit in the bar under it. */
  const showSide = $derived((grouped && groupImages.length > 0) || (!together && ownImages.length > 0));
  let partStrip = $state<HTMLDivElement>();

  // The part on screen stays in view in the bar.
  $effect(() => {
    current;
    together;
    partStrip?.querySelector('.active')?.scrollIntoView({ inline: 'center', block: 'nearest', behavior: 'smooth' });
  });
  const index = $derived(parts.findIndex((p) => p.id === current.id));
  const size = $derived.by(() => {
    if (meshes.length === 0) return together ? null : current.dims;
    const min = [0, 1, 2].map((i) => Math.min(...meshes.map((m) => m.min[i])));
    const max = [0, 1, 2].map((i) => Math.max(...meshes.map((m) => m.max[i])));
    return [0, 1, 2].map((i) => max[i] - min[i]);
  });
  const hasSupports = $derived(meshes.some((m) => m.supports));
  const layerCount = $derived(
    modelHeight > 0 ? Math.max(1, Math.ceil(modelHeight / settings.layerHeight - 1e-6)) : 0,
  );
  const triangles = $derived(
    meshes.length > 0 ? meshes.reduce((n, m) => n + m.triangles, 0) : together ? null : current.triangles,
  );

  onMount(() => {
    scene = new ModelScene(canvas);
    scene.onHeight = (height) => (modelHeight = height);
    // The rings on the model turned it by hand.
    scene.onRotate = turnTo;
    scene.setViewListener((view, isFlat) => {
      axisView = view;
      flat = isFlat;
    });
    return () => {
      stopSweep();
      scene?.dispose();
    };
  });

  $effect(() => scene?.setSupportsVisible(showSupports));

  $effect(() => {
    const [x, y, z] = scale;
    scene?.setScale(x, y, z);
  });

  $effect(() => {
    scene?.setLayer(layer === null || layer >= layerCount ? null : layer * settings.layerHeight);
  });

  function setLayer(next: number | null) {
    stopSweep();
    layer = next === null || next >= layerCount ? null : Math.max(1, next);
  }

  /** Time of one way of the layer sweep, in ms. */
  const SWEEP_MS = 2400;
  /** Animation frame of the running layer sweep, or 0. */
  let sweepFrame = 0;
  /** The next hollowing comes from Apply, so it gets a sweep when done. */
  let sweepNext = false;

  /**
   * Runs the layer preview from the top layer down to the first and back up, as if
   * the hollowing were built live. Any layer change by the user stops it.
   */
  function sweep() {
    stopSweep();
    if (layerCount < 2 || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const start = performance.now();
    const ease = (t: number) => (t < 0.5 ? 2 * t * t : 1 - (-2 * t + 2) ** 2 / 2);
    const frame = (now: number) => {
      const t = (now - start) / SWEEP_MS;
      if (t >= 2) {
        sweepFrame = 0;
        layer = null;
        return;
      }
      // Down in the first half, up again in the second.
      const depth = ease(t < 1 ? t : 2 - t);
      layer = Math.max(1, Math.round(layerCount * (1 - depth)));
      sweepFrame = requestAnimationFrame(frame);
    };
    sweepFrame = requestAnimationFrame(frame);
  }

  function stopSweep() {
    cancelAnimationFrame(sweepFrame);
    sweepFrame = 0;
  }

  /** Keeps the cut at about the same height. */
  function setLayerHeight(value: number) {
    if (layer !== null) layer = Math.max(1, Math.round((layer * settings.layerHeight) / value));
    settings = { ...settings, layerHeight: value };
  }

  $effect(() => saveViewerSettings(settings));

  $effect(() => {
    const degrees = rotation;
    untrack(() => scene)?.setRotation(degrees);
  });

  /** Turns the model as the user asks, unless the rotation is locked. */
  function turnTo(degrees: [number, number, number]) {
    if (rotationLocked || degrees.every((d, i) => d === rotation[i])) return;
    remember();
    rotation = degrees;
  }

  // The rings to turn the model show in the Model, Drill Holes and Orient actions, once a
  // single model is on screen and the rotation is not locked.
  $effect(() => {
    const on =
      (tool === 'model' || tool === 'drill' || tool === 'orient') &&
      !rotationLocked &&
      !together &&
      !loading &&
      !error &&
      meshes.length > 0;
    untrack(() => scene)?.setRotationGizmo(on);
  });

  $effect(() => {
    const indices = filled;
    untrack(() => scene)?.setFilled(indices);
  });

  // Segmentation runs in Rust on the file; its parts are painted in the Segment action only.
  $effect(() => {
    const applied = segmentApplied;
    const ready = applied !== null && !together && !loading && !error;
    const id = current.id;
    segmentResult = null;
    segmentMerges = [];
    painting = false;
    brushPart = 0;
    split = 'none';
    segmentError = null;
    untrack(() => scene)?.setSegments(null);
    if (!ready || applied === null) {
      segmentBusy = false;
      return;
    }
    const abort = new AbortController();
    segmentBusy = true;
    fetch(segmentUrl(id, applied), { signal: abort.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        // `volume:triangles` per part, largest first.
        const parts = (res.headers.get('x-parts') ?? '')
          .split(',')
          .filter(Boolean)
          .map((p) => {
            const [v, t] = p.split(':').map(Number);
            return { volume: v, triangles: t };
          });
        scene?.setSegments(new Uint16Array(await res.arrayBuffer()));
        segmentResult = { parts };
      })
      .catch((e) => {
        if (!abort.signal.aborted) segmentError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!abort.signal.aborted) segmentBusy = false;
      });
    return () => abort.abort();
  });

  // Clicks drill holes in the Drill Holes action, once there are cavities to drain.
  $effect(() => {
    const on = tool === 'drill' && !together && hollowResult !== null && hollowResult.cavity > 0;
    const diameter = settings.drillDiameter;
    // Deep enough to reach a cavity through a wall, however it slants.
    const depth = Math.max(10, (hollowApplied ?? existing?.wall ?? 0) * 4);
    untrack(() => scene)?.setDrill(on ? { diameter, depth, onhole: (hole) => {
            remember();
            holes = [...holes, hole];
          },
        } : null);
  });

  // Other walls: the pooling worked out no longer applies.
  $effect(() => {
    hollowResult;
    filled;
    pooling = null;
  });

  $effect(() => {
    const on = pooling !== null && poolingShown && tool === 'drill';
    const values = on ? (poolView === 'impact' ? pooling!.impact : pooling!.depths) : null;
    untrack(() => scene)?.setPooling(values, poolView);
  });

  /** Drills a hole draining `spot` from the nearest point of the surface, then finds the pools left. */
  function drillSpot(spot: PoolSpot) {
    const hole = scene?.holeTo(spot, settings.drillDiameter);
    if (!hole) return;
    remember();
    holes = [...holes, hole];
    findPools();
  }

  function findPools() {
    poolingBusy = true;
    // A frame first, so the panel shows it is working.
    requestAnimationFrame(() =>
      setTimeout(() => {
        const result = scene?.computePooling(holes);
        pooling = result ? { ...result, for: poolingFor } : null;
        poolingShown = true;
        poolingBusy = false;
      }),
    );
  }

  $effect(() => {
    const shown = hollowResult !== null ? holes : [];
    const bright = tool === 'drill' ? pointedHole : null;
    untrack(() => scene)?.setHoles(shown, bright, holesCut);
  });

  // Cavities the app hollowed when it saved the model, from the notes beside it.
  $effect(() => {
    const id = current.id;
    existing = null;
    if (together || loading || error || meshes.length !== 1) return;
    const abort = new AbortController();
    fetch(cavitiesUrl(id), { signal: abort.signal })
      .then((res) => {
        if (!res.ok) return;
        // `volume:start:count` per cavity, largest first.
        const cavities = (res.headers.get('x-cavities') ?? '')
          .split(',')
          .filter(Boolean)
          .map((c) => {
            const [volume, start, count] = c.split(':').map(Number);
            return { volume, start, count };
          });
        const wall = Number(res.headers.get('x-wall'));
        // Runs past the end belong to another version of the file.
        const triangles = meshes[0]?.triangles ?? 0;
        if (cavities.length > 0 && cavities.every((c) => c.start + c.count <= triangles)) {
          existing = { cavities, wall: wall > 0 ? wall : null };
        }
      })
      .catch(() => {});
    return () => abort.abort();
  });

  /** A length in mm, to a hundredth under 100 mm. */
  const length = (v: number) => (v < 100 ? v.toFixed(2) : v.toFixed(1));
  /** mm² as cm² once that big. */
  const area = (v: number) => (v < 100 ? `${v.toFixed(1)} mm²` : `${(v / 100).toFixed(v < 10_000 ? 2 : 1)} cm²`);

  function snapshot(): Edit {
    return { scale, rotation, hollowApplied, filled, holes, holesCut, repairedShown, cuts };
  }

  /** Keeps the changes as they are before the user changes them, to undo. */
  function remember() {
    undoStack = [...undoStack.slice(1 - UNDO_LIMIT), snapshot()];
    redoStack = [];
  }

  /**
   * Brings the changes back as `edit` has them. A new hollowing or scale works the
   * hollowing out again, which starts without holes: those come back once it is ready.
   */
  function restore(edit: Edit) {
    const reload = edit.hollowApplied !== hollowApplied || JSON.stringify(edit.scale) !== JSON.stringify(scale);
    scale = edit.scale;
    rotation = edit.rotation;
    hollowApplied = edit.hollowApplied;
    repairedShown = edit.repairedShown;
    cuts = edit.cuts;
    if (pickedCut !== null && !cuts.some((c) => c.id === pickedCut)) pickedCut = null;
    if (reload) {
      pendingEdit = edit;
    } else {
      filled = edit.filled;
      holes = edit.holes;
      holesCut = edit.holesCut;
    }
  }

  /** Puts back the cavities, holes and cut waiting for the hollowing, if any. */
  function restorePending() {
    const edit = pendingEdit;
    pendingEdit = null;
    if (!edit) return;
    filled = edit.filled;
    holes = edit.holes;
    holesCut = edit.holesCut;
  }

  function undo() {
    const edit = undoStack.at(-1);
    if (!edit) return;
    redoStack = [...redoStack, snapshot()];
    undoStack = undoStack.slice(0, -1);
    restore(edit);
  }

  function redo() {
    const edit = redoStack.at(-1);
    if (!edit) return;
    undoStack = [...undoStack, snapshot()];
    redoStack = redoStack.slice(0, -1);
    restore(edit);
  }

  function measureWalls() {
    const id = current.id;
    const factors = scale;
    const key = scaleKey;
    const body = meshes[0];
    if (!body) return;
    thicknessBusy = true;
    thicknessError = null;
    fetch(thicknessUrl(id, factors))
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        const walls = new Float32Array(await res.arrayBuffer());
        if (current.id !== id || walls.length !== body.triangles) return;
        // Areas as scaled, the triangles ordered by wall; unknown walls left out.
        const p = body.positions;
        const [sx, sy, sz] = factors;
        const known: number[] = [];
        let unknown = 0;
        const areas = new Float64Array(walls.length);
        for (let t = 0; t < walls.length; t++) {
          if (Number.isNaN(walls[t])) {
            unknown++;
            continue;
          }
          known.push(t);
          const o = t * 9;
          const [ax, ay, az] = [(p[o + 3] - p[o]) * sx, (p[o + 4] - p[o + 1]) * sy, (p[o + 5] - p[o + 2]) * sz];
          const [bx, by, bz] = [(p[o + 6] - p[o]) * sx, (p[o + 7] - p[o + 1]) * sy, (p[o + 8] - p[o + 2]) * sz];
          areas[t] = Math.hypot(ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx) / 2;
        }
        const order = Uint32Array.from(known).sort((a, b) => walls[a] - walls[b]);
        const area = new Float64Array(order.length);
        let sum = 0;
        order.forEach((t, i) => (area[i] = sum += areas[t]));
        thickness = { walls, order, area, unknown, for: key };
      })
      .catch((e) => {
        if (current.id === id) thicknessError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (current.id === id) thicknessBusy = false;
      });
  }

  // A new model, or another part: no walls measured yet, nothing measured, no history.
  $effect(() => {
    current;
    thickness = null;
    thicknessError = null;
    measured = null;
    undoStack = [];
    redoStack = [];
    pendingEdit = null;
  });

  // The thickness map shows in the Thickness action; the walls stay known for the ruler.
  $effect(() => {
    // Measured at another scale, the walls no longer hold.
    const walls = thickness && thickness.for === scaleKey ? thickness.walls : null;
    const min = tool === 'thickness' && !together ? settings.minWall : null;
    untrack(() => scene)?.setThicknessMap(walls, min);
  });

  $effect(() => {
    const on = measuring && !loading && !error && meshes.length > 0;
    untrack(() => scene)?.setMeasure(on ? (m) => (measured = m) : null);
  });

  $effect(() => {
    const on = measureCircle;
    untrack(() => scene)?.setMeasureCircle(on);
  });

  $effect(() => {
    const radius = settings.measureRadius;
    untrack(() => scene)?.setMeasureRadius(radius);
  });

  function setMeasuring(on: boolean) {
    measuring = on;
    // The brush would paint where the ruler clicks, and the knife draw.
    if (on) {
      painting = false;
      drawingCut = false;
      placingPin = false;
    }
  }

  function analyzeOrientations() {
    const id = current.id;
    const factors = scale;
    const key = orientFor;
    orientBusy = true;
    orientError = null;
    fetch(orientUrl(id, factors))
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        const survey = readSurvey(await res.arrayBuffer());
        if (current.id === id) orientSurvey = { ...survey, for: key };
      })
      .catch((e) => {
        if (current.id === id) orientError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (current.id === id) orientBusy = false;
      });
  }

  // A new model, or another part: nothing surveyed yet.
  $effect(() => {
    current;
    orientSurvey = null;
    orientNow = null;
    orientMarks = null;
    orientError = null;
  });

  $effect(() => {
    const on = tool === 'orient' && !together && showOrientSphere ? orientSurvey : null;
    untrack(() => scene)?.setOrientSphere(on);
    untrack(() => scene)?.setOrientPick(
      tool === 'orient' && orientSurvey && !rotationLocked ? (down) => turnTo(turnFacingDown(down)) : null,
    );
  });

  // The side facing the plate now, measured a moment after the model stops turning.
  $effect(() => {
    const survey = orientSurvey;
    const on = tool === 'orient' && !together && survey !== null;
    rotation;
    const factors = scale;
    const id = current.id;
    if (!on) {
      orientNow = null;
      orientMarks = null;
      return;
    }
    const abort = new AbortController();
    const timer = setTimeout(() => {
      const down = untrack(() => scene)?.facingDown;
      if (!down) return;
      fetch(orientMapUrl(id, factors, down), { signal: abort.signal })
        .then(async (res) => {
          if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
          const [overhang, islands, cups, flat, height] = (res.headers.get('x-parts') ?? '').split(',').map(Number);
          const parts = { overhang, islands, cups, flat, height };
          orientMarks = new Uint8Array(await res.arrayBuffer());
          orientNow = { parts, score: rate(parts, survey!) };
        })
        .catch(() => {});
    }, 250);
    return () => {
      clearTimeout(timer);
      abort.abort();
    };
  });

  $effect(() => {
    const marks = tool === 'orient' && showOrientMap ? orientMarks : null;
    untrack(() => scene)?.setOrientMap(marks);
  });

  // The check runs in Rust on the file when asked for in the Repair action.
  $effect(() => {
    const wanted = repairWanted && !together && !loading && !error && meshes.length > 0;
    if (!wanted || untrack(() => repairResult !== null || repairError !== null)) return;
    const id = current.id;
    const abort = new AbortController();
    repairBusy = true;
    fetch(repairUrl(id), { signal: abort.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        const [shellCount, holes, flipped, degenerate, duplicate] = (res.headers.get('x-counts') ?? '')
          .split(',')
          .map(Number);
        const [openEdges, nonManifold] = (res.headers.get('x-edges') ?? '').split(',').map(Number);
        // `triangles:volume:open edges:marks` per shell, largest first.
        const shells = (res.headers.get('x-shells') ?? '')
          .split(',')
          .filter(Boolean)
          .map((s) => {
            const [t, v, o, marks] = s.split(':');
            return {
              triangles: Number(t),
              volume: Number(v),
              openEdges: Number(o),
              inside: marks.includes('i'),
              crossing: marks.includes('c'),
              inverted: marks.includes('v'),
            };
          });
        const body = await res.arrayBuffer();
        const triangles = meshes[0]?.triangles ?? 0;
        const flagsAt = Math.ceil((triangles * 2) / 4) * 4;
        const edgesAt = flagsAt + Math.ceil(triangles / 4) * 4;
        scene?.setRepair({
          shells: new Uint16Array(body, 0, triangles),
          flags: new Uint8Array(body, flagsAt, triangles),
          open: new Float32Array(body, edgesAt, openEdges * 6),
          nonManifold: new Float32Array(body, edgesAt + openEdges * 24, nonManifold * 6),
        });
        repairResult = { shells, shellCount, holes, openEdges, nonManifold, flipped, degenerate, duplicate };
      })
      .catch((e) => {
        if (!abort.signal.aborted) repairError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!abort.signal.aborted) repairBusy = false;
      });
    return () => {
      abort.abort();
      repairBusy = false;
    };
  });

  $effect(() => {
    const on = tool === 'repair' && !together && repairResult !== null;
    untrack(() => scene)?.setRepairVisible(on);
  });

  // The repaired model is worked out in Rust on the file, once asked for.
  $effect(() => {
    const wanted = repairFixWanted && !together && !loading && !error && meshes.length > 0;
    if (!wanted || untrack(() => repairFix !== null || repairFixError !== null)) return;
    const id = current.id;
    const abort = new AbortController();
    repairFixBusy = true;
    fetch(repairFixUrl(id), { signal: abort.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        const [shells, triangles, flipped, holes] = (res.headers.get('x-fixed') ?? '').split(',').map(Number);
        const [shellsLeft, holesLeft, nonManifold, flippedLeft, degenerate, duplicate] = (
          res.headers.get('x-after') ?? ''
        )
          .split(',')
          .map(Number);
        scene?.setRepaired(decode(await res.arrayBuffer()));
        repairedShown = true;
        repairFix = {
          fixed: { shells, triangles, flipped, holes },
          left: { shells: shellsLeft, holes: holesLeft, nonManifold, flipped: flippedLeft, degenerate, duplicate },
        };
      })
      .catch((e) => {
        if (!abort.signal.aborted) repairFixError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!abort.signal.aborted) repairFixBusy = false;
      });
    return () => {
      abort.abort();
      repairFixBusy = false;
    };
  });

  $effect(() => {
    const shown = repairedShown && repairFix !== null;
    untrack(() => scene)?.setRepairedVisible(shown);
  });

  $effect(() => {
    const merges = segmentMerges;
    untrack(() => scene)?.setSegmentMerges(merges);
  });

  $effect(() => {
    const on = tool === 'segment' && segmentMode === 'parts' && !together && segmentResult !== null;
    untrack(() => scene)?.setSegmentsVisible(on);
  });

  // Leaving the Segment action joins the parts again, and so does going from one mode to the other.
  $effect(() => {
    segmentMode;
    if (tool !== 'segment') split = 'none';
    untrack(() => {
      if (tool === 'segment') split = 'none';
      drawingCut = false;
      placingPin = false;
      painting = false;
    });
  });

  const cutting = $derived(
    tool === 'segment' && segmentMode === 'cut' && !together && !loading && !error && meshes.length > 0,
  );

  // The cuts drawn on the model while they are worked on.
  $effect(() => {
    const on = cutting;
    const list = cuts;
    const picked = pickedCut;
    const shown = list.map((c) => ({
      ...c,
      pin: c.connector.shape !== 'none' && c.connector.at ? { at: c.connector.at, width: c.connector.diameter } : null,
    }));
    untrack(() => scene)?.setCuts(on ? shown : [], picked, on ? moveCut : null);
  });

  $effect(() => {
    const on = placingPin && cutting && pickedCut !== null && split === 'none';
    untrack(() => scene)?.setPinPlacer(on ? pinPlaced : null);
  });

  /** A click on the picked cut's disc: its pin goes there. */
  function pinPlaced(at: [number, number, number]) {
    placingPin = false;
    const picked = cuts.find((c) => c.id === pickedCut);
    if (picked) changeCut(picked.id, { connector: { ...picked.connector, at } });
  }

  $effect(() => {
    const mode = cutGizmo;
    untrack(() => scene)?.setCutGizmo(mode);
  });

  $effect(() => {
    const on = drawingCut && cutting;
    untrack(() => scene)?.setKnife(on ? knifeDrew : null);
  });

  /** A line drawn across the model: a new cut there, or why there is none. */
  function knifeDrew(cut: KnifeCut | null) {
    drawingCut = false;
    if (!cut) {
      cutHint = 'Draw the line right across a part, from one side to the other.';
      return;
    }
    cutHint = null;
    remember();
    const id = nextCut++;
    cuts = [...cuts, { id, ...cut, connector: newConnector() }];
    pickedCut = id;
  }

  /** A connector as last set, for a new cut. */
  function newConnector(): PlaneCut['connector'] {
    return {
      shape: settings.cutShape,
      diameter: settings.cutDiameter,
      length: settings.cutLength,
      side: 'smaller',
      pair: false,
      at: null,
    };
  }

  /** The borders between the parts found, as cuts on planes in the Cut mode. */
  function cutAtBorders() {
    const found = scene?.segmentBorderCuts(segmentMerges);
    if (!found) return;
    const bent = found.bent > 0 ? `${found.bent} ${found.bent === 1 ? 'border bends' : 'borders bend'} too much for a plane and got no cut.` : null;
    if (found.cuts.length > 0) {
      remember();
      cuts = [...cuts, ...found.cuts.map((c) => ({ id: nextCut++, ...c, connector: newConnector() }))];
      pickedCut = null;
    }
    segmentMode = 'cut';
    cutHint = found.cuts.length === 0 ? (bent ?? 'The parts share no border.') : bent;
  }

  /** The arrows let go of a cut: it stays where they left it. */
  function moveCut(id: number, origin: [number, number, number], normal: [number, number, number]) {
    remember();
    cuts = cuts.map((c) => {
      if (c.id !== id) return c;
      // The pin's spot goes along with the cut.
      const at = c.connector.at?.map((v, a) => v + origin[a] - c.origin[a]) as [number, number, number] | undefined;
      return { ...c, origin, normal, connector: { ...c.connector, at: at ?? null } };
    });
  }

  function changeCut(id: number, patch: Partial<Omit<PlaneCut, 'id'>>) {
    remember();
    cuts = cuts.map((c) => (c.id === id ? { ...c, ...patch, connector: { ...c.connector, ...patch.connector } } : c));
    // New cuts get the connector last set.
    const connector = patch.connector;
    if (connector) {
      settings = {
        ...settings,
        cutShape: connector.shape ?? settings.cutShape,
        cutDiameter: connector.diameter ?? settings.cutDiameter,
        cutLength: connector.length ?? settings.cutLength,
      };
    }
  }

  function deleteCut(id: number) {
    remember();
    cuts = cuts.filter((c) => c.id !== id);
    if (pickedCut === id) pickedCut = null;
  }

  /** Cuts the model in Rust with the cuts and changes as they are now, then shows the pieces apart. */
  function buildPieces() {
    const id = current.id;
    const key = cutKey;
    const plan = cutPlan;
    drawingCut = false;
    cutBusy = true;
    cutError = null;
    fetch(cutUrl(id), {
      method: 'POST',
      // A simple request (plain text), so the page does not ask the protocol first.
      headers: { 'Content-Type': 'text/plain' },
      body: JSON.stringify(plan),
    })
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        const outcomes = (res.headers.get('x-cuts') ?? '')
          .split(',')
          .filter(Boolean)
          .map((c) => {
            const [faces, connectors, shrunk, skipped] = c.split(':').map(Number);
            return { faces, connectors, shrunk, skipped };
          });
        const volumes = (res.headers.get('x-volumes') ?? '').split(',').filter(Boolean).map(Number);
        const holes = Number(res.headers.get('x-holes') ?? 0);
        const buffer = await res.arrayBuffer();
        const view = new DataView(buffer);
        const pieces: Float32Array[] = [];
        let at = 4;
        for (let i = view.getUint32(0, true); i > 0; i--) {
          const triangles = view.getUint32(at, true);
          pieces.push(new Float32Array(buffer.slice(at + 4, at + 4 + triangles * 36)));
          at += 4 + triangles * 36;
        }
        if (current.id !== id) return;
        cutResult = { pieces, volumes, outcomes, holes, for: key };
        split = 'none';
        if (pieces.length > 1) requestAnimationFrame(() => openSplit('apart'));
      })
      .catch((e) => {
        if (current.id === id) cutError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (current.id === id) cutBusy = false;
      });
  }

  /** Parts as objects of their own, moving apart from in place. */
  function openSplit(mode: 'none' | 'apart' | 'together') {
    if (mode !== 'none' && split === 'none') {
      // About a sixth of the model's size apart, to start with.
      const diagonal = Math.hypot(...(size ?? [100, 100, 100]).map((v, i) => v * scale[i]));
      splitDistance = Math.round(diagonal * 0.15);
      painting = false;
      drawingCut = false;
      placingPin = false;
      // Into objects first, in place, so they glide apart from there.
      split = 'together';
      requestAnimationFrame(() => (split = mode));
      return;
    }
    split = mode;
  }

  /** The split as last placed: moving between apart and together glides, the slider follows at once. */
  let placedSplit: typeof split = 'none';

  // The parts (or the pieces of the Cut mode) as objects of their own, apart by the slider or together.
  $effect(() => {
    const pieces = segmentMode === 'cut' ? (cutResult?.pieces ?? null) : null;
    const ready = segmentMode === 'cut' ? pieces !== null : segmentResult !== null;
    const on = split !== 'none' && tool === 'segment' && !together && ready;
    const distance = split === 'apart' ? splitDistance : 0;
    const glide = placedSplit !== 'none' && placedSplit !== split;
    placedSplit = on ? split : 'none';
    untrack(() => scene)?.setSplitPieces(pieces);
    untrack(() => scene)?.setSplit(on ? distance : null, glide);
    if (!on) splitSolo = null;
  });

  $effect(() => {
    const part = splitSolo;
    untrack(() => scene)?.setSplitSolo(part);
  });

  // Once apart, the cuts are closed in Rust, by the parts as painted and merged.
  $effect(() => {
    const on = splitOn && segmentMode === 'parts' && segmentResult !== null;
    splitOpen = null;
    splitMoved = 0;
    splitCurved = 0;
    splitError = null;
    if (!on) {
      splitBusy = false;
      return;
    }
    const labels = untrack(() => scene?.segmentLabels);
    if (!labels) return;
    const merges = untrack(() => segmentMerges);
    const effective = labels.map((l) => merges[l] ?? l);
    const abort = new AbortController();
    splitBusy = true;
    fetch(splitUrl(untrack(() => current.id)), {
      method: 'POST',
      // A simple request (plain text), so the page does not ask the protocol first.
      headers: { 'Content-Type': 'text/plain' },
      body: effective.buffer,
      signal: abort.signal,
    })
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        const open = (res.headers.get('x-open') ?? '')
          .split(',')
          .filter(Boolean)
          .map((pair) => pair.split('-').map(Number) as [number, number]);
        const buffer = await res.arrayBuffer();
        const view = new DataView(buffer);
        // The parts as cut, when some cut was moved onto a plane.
        const relabelled = view.getUint32(0, true);
        const moved = relabelled > 0 ? new Uint16Array(buffer.slice(4, 4 + relabelled * 2)) : null;
        let at = 4 + Math.ceil(relabelled / 2) * 4;
        const caps = new Map<number, Float32Array>();
        const count = view.getUint32(at, true);
        at += 4;
        for (let i = count; i > 0; i--) {
          const part = view.getUint16(at, true);
          const triangles = view.getUint32(at + 4, true);
          caps.set(part, new Float32Array(buffer.slice(at + 8, at + 8 + triangles * 36)));
          at += 8 + triangles * 36;
        }
        scene?.setSplitCaps(caps, moved);
        splitOpen = open;
        splitMoved = Number(res.headers.get('x-moved') ?? 0);
        splitCurved = Number(res.headers.get('x-curved') ?? 0);
      })
      .catch((e) => {
        if (!abort.signal.aborted) splitError = String(e?.message ?? e);
      })
      .finally(() => {
        if (!abort.signal.aborted) splitBusy = false;
      });
    return () => abort.abort();
  });

  // The brush paints only over a segmentation shown in the Segment action, joined.
  $effect(() => {
    const on =
      painting && !splitOn && tool === 'segment' && segmentMode === 'parts' && !together && segmentResult !== null;
    const brush = on ? { radius: settings.brushSize, part: brushPart, onstroke: strokeDone } : null;
    untrack(() => scene)?.setBrush(brush);
  });

  /** Volumes of the painted parts are being measured again; newer strokes cancel older ones. */
  let volumesRequest: AbortController | null = null;

  /** After a stroke: count the triangles of each part, and measure their volumes again in Rust. */
  function strokeDone() {
    const labels = scene?.segmentLabels;
    const result = segmentResult;
    if (!labels || !result) return;
    // A million labels: count them in one pass, no spreading into Math.max.
    let count = result.parts.length;
    for (const l of labels) if (l >= count) count = l + 1;
    const triangles = new Array<number>(count).fill(0);
    for (const l of labels) triangles[l]++;
    const parts = Array.from({ length: count }, (_, i) => ({
      volume: result.parts[i]?.volume ?? 0,
      triangles: triangles[i],
    }));
    segmentResult = { parts };
    volumesRequest?.abort();
    const abort = new AbortController();
    volumesRequest = abort;
    // A simple request (plain text), so the page does not ask the protocol first.
    fetch(segmentVolumesUrl(current.id), {
      method: 'POST',
      headers: { 'Content-Type': 'text/plain' },
      body: labels.slice().buffer,
      signal: abort.signal,
    })
      .then((res) => (res.ok ? res.text() : Promise.reject(new Error(`HTTP ${res.status}`))))
      .then((text) => {
        const volumes = text.split(',').map(Number);
        // A newer stroke or segmentation replaced these parts meanwhile.
        if (segmentResult?.parts !== parts) return;
        segmentResult = { parts: parts.map((p, i) => ({ ...p, volume: volumes[i] ?? 0 })) };
      })
      .catch(() => {});
  }

  // While picking cavities to fill, the others are dimmed.
  $effect(() => {
    const indices = tool === 'fill' ? selected : null;
    filled;
    hollowResult;
    untrack(() => scene)?.setSelected(indices);
  });

  $effect(() => {
    // Only in the Hollow action, and while there are cavities to show.
    const open = (hollowResult?.cavities.length ?? 0) - filled.length;
    const on = showCavities && (tool === 'hollow' || tool === 'fill' || tool === 'drill') && !together && open > 0;
    untrack(() => scene)?.setCavitiesVisible(on);
  });

  // Hollowing runs in Rust on the file, at the scale on screen, so walls are as printed.
  $effect(() => {
    const wall = hollowApplied;
    const ready = wall !== null && !together && !loading && !error;
    const id = current.id;
    const factors = scale;
    hollowResult = null;
    hollowError = null;
    holes = [];
    const known = existing;
    if (!ready || wall === null) {
      hollowBusy = false;
      const shown = known !== null && known.cavities.length > 0 && !together && !loading && !error;
      if (!shown) {
        untrack(() => scene)?.setHollow(null);
        restorePending();
        return;
      }
      // Already hollow: its own cavity walls stand for the hollowing.
      const body = untrack(() => meshes[0]);
      const triangles = known.cavities.reduce((n, c) => n + c.count, 0);
      const positions = new Float32Array(triangles * 9);
      let at = 0;
      for (const c of known.cavities) {
        positions.set(body.positions.subarray(c.start * 9, (c.start + c.count) * 9), at);
        at += c.count * 9;
      }
      untrack(() => scene)?.setHollow(
        { triangles, min: body.min, max: body.max, positions },
        known.cavities.map((c) => c.count),
      );
      untrack(() => scene)?.setExistingCavities(known.cavities);
      hollowResult = {
        volume: 0,
        cavity: known.cavities.reduce((n, c) => n + c.volume, 0),
        cavities: known.cavities.map((c) => ({ volume: c.volume, triangles: c.count })),
      };
      filled = [];
      holesCut = false;
      restorePending();
      return;
    }
    untrack(() => scene)?.setExistingCavities(null);
    const abort = new AbortController();
    hollowBusy = true;
    fetch(hollowUrl(id, wall, factors), { signal: abort.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);
        const volume = Number(res.headers.get('x-volume'));
        const cavity = Number(res.headers.get('x-cavity'));
        // `volume:triangles` per cavity, largest first.
        const cavities = (res.headers.get('x-cavities') ?? '')
          .split(',')
          .filter(Boolean)
          .map((c) => {
            const [v, t] = c.split(':').map(Number);
            return { volume: v, triangles: t };
          });
        scene?.setHollow(
          decode(await res.arrayBuffer()),
          cavities.map((c) => c.triangles),
        );
        hollowResult = { volume, cavity, cavities };
        filled = [];
        // Holes went to the cavities of the last hollowing.
        holes = [];
        holesCut = false;
        restorePending();
        if (sweepNext && cavity > 0) sweep();
        sweepNext = false;
      })
      .catch((e) => {
        if (abort.signal.aborted) return;
        hollowError = e instanceof Error ? e.message : String(e);
        pendingEdit = null;
        sweepNext = false;
      })
      .finally(() => {
        if (!abort.signal.aborted) hollowBusy = false;
      });
    return () => abort.abort();
  });

  $effect(() => {
    const id = model.group?.id;
    reload;
    if (id === undefined) return;
    let stale = false;
    groupParts(id)
      .then((list) => {
        if (!stale) parts = list;
      })
      .catch(() => {});
    return () => (stale = true);
  });

  /** Changes only when the set of parts does, not when they are reloaded. */
  const partIds = $derived(parts.map((p) => p.id).join());

  $effect(() => {
    // Reloading the parts (e.g. after an image change) must not refetch the meshes.
    const showAll = together && partIds.includes(',');
    current;
    const list = untrack(() => (showAll ? parts : [current]));
    const colored = list.length > 1;
    const abort = new AbortController();
    loading = true;
    error = null;
    progress = null;
    meshes = [];
    // Each model starts whole, solid and at its own size.
    stopSweep();
    layer = null;
    scale = [1, 1, 1];
    rotation = [0, 0, 0];
    scaleLocked = false;
    rotationLocked = false;
    cuts = [];
    pickedCut = null;
    drawingCut = false;
    placingPin = false;
    cutHint = null;
    cutResult = null;
    cutError = null;
    hollowApplied = null;
    showCavities = true;
    filled = [];
    segmentApplied = null;
    repairWanted = false;
    repairResult = null;
    repairError = null;
    repairFixWanted = false;
    repairFix = null;
    repairFixError = null;
    const loaded = list.map(() => 0);
    const totals: (number | null)[] = list.map(() => null);
    const report = () => {
      const known = totals.every((t) => t !== null);
      const total = totals.reduce<number>((n, t) => n + (t ?? 0), 0);
      progress = known && total > 0 ? loaded.reduce((n, l) => n + l, 0) / total : null;
    };
    Promise.all(
      list.map((m, i) =>
        loadMesh(
          meshUrl(m.id),
          (l, t) => {
            loaded[i] = l;
            totals[i] = t;
            report();
          },
          abort.signal,
        ),
      ),
    )
      .then((data) => {
        meshes = data;
        scene?.setParts(data.map((d, i) => ({ data: d, color: colored ? partColor(i) : undefined })));
      })
      .catch((e) => {
        if (!abort.signal.aborted) error = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!abort.signal.aborted) loading = false;
      });
    return () => abort.abort();
  });

  /** The changes on screen, as they would be saved. */
  const saveEdits = $derived.by((): SaveEdits => {
    const hollowed = hollowApplied !== null && hollowResult !== null && hollowResult.cavity > 0;
    const kept = hollowApplied === null && existing !== null;
    return {
      cavities: kept ? existing!.cavities.map((c, i) => ({ ...c, filled: filled.includes(i) })) : [],
      repaired: repairFix !== null && repairedShown,
      hollow: hollowed ? { wall: hollowApplied!, filled } : null,
      // Only holes cut through (Apply) into a cavity, as the view shows them.
      holes:
        (hollowed || kept) && holesCut
          ? holes
              .filter((h) => h.cavity !== null && !filled.includes(h.cavity))
              .slice(0, MAX_CUT_HOLES)
              .map(({ at, dir, length, diameter }) => ({ at, dir, length, diameter }))
          : [],
      scale: scale as [number, number, number],
      rotation,
    };
  });

  /** What the Cut mode sends Rust: the changes on screen, the cuts and how the pieces fit. */
  const cutPlan = $derived.by(
    (): CutPlan => ({
      edits: saveEdits,
      cuts: cuts.filter((c) => !c.off).map(({ id, off, ...cut }) => cut),
      fit: { clearance: settings.cutClearance, gap: settings.cutGap },
    }),
  );
  const cutKey = $derived(JSON.stringify(cutPlan));

  /** The changes in words, for the save dialog. */
  const saveChanges = $derived.by(() => {
    const e = saveEdits;
    const lines: string[] = [];
    if (e.repaired) lines.push('Repaired');
    if (e.hollow) {
      const open = (hollowResult?.cavities.length ?? 0) - e.hollow.filled.length;
      lines.push(`Hollowed with ${e.hollow.wall} mm walls (${open} ${open === 1 ? 'cavity' : 'cavities'})`);
    }
    const refilled = e.cavities.filter((c) => c.filled).length;
    if (refilled > 0) lines.push(`${refilled} ${refilled === 1 ? 'cavity' : 'cavities'} filled back to solid`);
    if (e.holes.length > 0) lines.push(`${e.holes.length} drain ${e.holes.length === 1 ? 'hole' : 'holes'} cut`);
    if (e.scale.some((f) => f !== 1)) lines.push(`Scaled to ${e.scale.map((f) => `${Math.round(f * 1000) / 10}%`).join(' × ')}`);
    if (e.rotation.some((d) => d !== 0)) lines.push(`Turned ${e.rotation.map((d) => `${d}°`).join(', ')} (X, Y, Z)`);
    return lines;
  });

  /** Why the model cannot be saved over, if it cannot. */
  const saveOverReason = $derived(
    current.archive !== null
      ? 'It is inside an archive: it can only be saved as a copy.'
      : current.format === 'ctp' || current.format === 'blend'
        ? `A .${current.format} file cannot be written: it can only be saved as a copy (.stl, .3mf or .obj).`
        : null,
  );

  /** Saves the pieces as cut now: in one file, or each in a file of its own. */
  function saveCut(together: boolean, format: 'stl' | '3mf' | 'obj') {
    return saveParts(current.id, cutPlan, together, format);
  }

  async function save(copy: boolean) {
    const saved = await saveModel(current.id, saveEdits, copy);
    // Saved over: the file is the changed model now, so it opens afresh.
    if (saved && !copy) current = { ...current };
    return saved;
  }

  function step(delta: number) {
    if (parts.length < 2) return;
    together = false;
    current = parts[(Math.max(index, 0) + delta + parts.length) % parts.length];
  }

  function show(part: ModelSummary) {
    together = false;
    current = part;
  }

  async function addImages() {
    if (!group) return;
    await onaddimages(group, current);
    reload++;
  }

  async function removeImage(name: string) {
    if (!group) return;
    await onremoveimage(group, name);
    reload++;
  }

  function setOwnImages(model: ModelSummary, list: string[]) {
    edited = new Map(edited).set(model.id, list);
  }

  async function addOwnImages() {
    const model = current;
    const before = ownImages;
    const added = await onaddmodelimages(model).catch(() => []);
    setOwnImages(model, [...before, ...added.filter((name) => !before.includes(name))]);
  }

  async function removeOwnImage(name: string) {
    const model = current;
    const before = ownImages;
    await onremovemodelimage(model, name).then(
      () => setOwnImages(model, before.filter((n) => n !== name)),
      () => {},
    );
  }

  function zoomStep(delta: number) {
    if (zoomed !== null) zoomed = (zoomed + delta + guides.length) % guides.length;
  }

  function onkeydown(e: KeyboardEvent) {
    // The grid already handled the key that opened the viewer.
    if (e.defaultPrevented) return;
    // Typing in a field (scale, layer height) is not a shortcut.
    if ((e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) && e.key !== 'Escape') return;
    if (zoomed !== null) {
      e.preventDefault();
      if (e.key === 'Escape' || e.key === ' ') zoomed = null;
      else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') zoomStep(e.key === 'ArrowRight' ? 1 : -1);
      return;
    }
    if ((e.metaKey || e.ctrlKey) && (e.key === 'z' || e.key === 'Z' || e.key === 'y')) {
      e.preventDefault();
      if (e.key === 'y' || e.shiftKey) redo();
      else undo();
      return;
    }
    if (e.key === 'Escape' && measuring) {
      e.preventDefault();
      setMeasuring(false);
    } else if (e.key === 'Escape' && (drawingCut || placingPin)) {
      e.preventDefault();
      drawingCut = false;
      placingPin = false;
    } else if ((e.key === 'Delete' || e.key === 'Backspace') && cutting && pickedCut !== null && split === 'none') {
      e.preventDefault();
      deleteCut(pickedCut);
    } else if (e.key === 'Escape' || e.key === ' ') {
      e.preventDefault();
      onclose();
    } else if (e.key === 'f' || e.key === 'F') {
      scene?.frame();
    } else if ((e.key === 'm' || e.key === 'M') && !together) {
      setMeasuring(!measuring);
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      e.preventDefault();
      step(e.key === 'ArrowRight' ? 1 : -1);
    } else if ((e.key === 'a' || e.key === 'A') && parts.length > 1) {
      together = !together;
    } else if ((e.key === 's' || e.key === 'S') && hasSupports) {
      showSupports = !showSupports;
    } else if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && layerCount > 0) {
      e.preventDefault();
      const delta = (e.key === 'ArrowUp' ? 1 : -1) * (e.shiftKey ? 10 : 1);
      setLayer((layer ?? layerCount) + delta);
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="overlay" role="dialog" aria-modal="true" aria-label={displayName(current.name)}>
  <header>
    <div class="title">
      {#if together && group}
        <strong>{group.name}</strong>
        <span class="path">All {parts.length} parts</span>
      {:else}
        <strong>{displayName(current.name)}</strong>
        <span class="path">{current.relPath}</span>
      {/if}
    </div>
    {#if !together && current.tagIds.length > 0}
      <div class="tags"><TagChips tagIds={current.tagIds} {tagsById} /></div>
    {/if}
    {#if group && parts.length > 1}
      <div class="parts" style:--group={groupColor(group.id)}>
        <button onclick={() => step(-1)} title="Previous part (←)">‹</button>
        <span class="part-label" title={group.name}>
          {together ? `${group.name}` : `Part ${index + 1} of ${parts.length}`}
        </span>
        <button onclick={() => step(1)} title="Next part (→)">›</button>
      </div>
    {/if}
    {#if !showSide}
      <button onclick={addOwnImages} title="Pick pictures to guide printing or painting this model">
        Guide images
      </button>
    {/if}
    <button onclick={() => scene?.frame()} title="Frame model (F)">Frame</button>
    <button onclick={onclose} title="Close (Esc or Space)">Close</button>
  </header>

  <div class="body">
    <div class="stage">
      <canvas bind:this={canvas}></canvas>
      {#if loading}
        <div class="center">
          {#if progress === null}
            <span>Reading file{together ? 's' : ''}…</span>
            <progress></progress>
          {:else}
            <span>Loading {Math.round(progress * 100)}%</span>
            <progress max="1" value={progress}></progress>
          {/if}
        </div>
      {:else if error}
        <div class="center error">{error}</div>
      {/if}
      <LayerSlider {layer} count={loading || error ? 0 : layerCount} onlayer={setLayer} />
      <QuickTools
        canUndo={undoStack.length > 0}
        canRedo={redoStack.length > 0}
        onundo={undo}
        onredo={redo}
        {measuring}
        onmeasure={setMeasuring}
        view={axisView}
        {flat}
        onview={lookAlong}
        onflat={(on) => scene?.setFlat(on)}
        {scaleLocked}
        {rotationLocked}
        onscalelock={(locked) => (scaleLocked = locked)}
        onrotationlock={(locked) => (rotationLocked = locked)}
      />
      {#if grouped && group}
        <!-- Every part of the group, like the actions above; pick one to show it alone. -->
        <div class="parts-bar" style:--group={groupColor(group.id)} role="toolbar" aria-label="Parts of {group.name}">
          <button class="all" class:active={together} onclick={() => (together = true)} title="Show all parts (A)">
            <b>{parts.length}</b>
            <span>All parts</span>
          </button>
          <div
            class="strip"
            bind:this={partStrip}
            onwheel={(e) => {
              // A mouse wheel scrolls the bar sideways.
              if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) partStrip!.scrollLeft += e.deltaY;
            }}
          >
            {#each parts as part, i (part.id)}
              <button
                class="part"
                class:active={!together && part.id === current.id}
                onclick={() => show(part)}
                title={part.relPath}
              >
                <span class="thumb">
                  {#if part.hasThumb && part.hash}
                    <img src={thumbUrl(part.hash)} alt="" draggable="false" decoding="async" />
                  {/if}
                  {#if together}
                    <span class="swatch" style:background={partColor(i)}></span>
                  {/if}
                </span>
                <span class="part-name">{displayName(part.name)}</span>
              </button>
            {/each}
          </div>
          {#if groupImages.length === 0}
            <button class="add" onclick={addImages} title="Pick pictures to guide assembly of the whole group">
              + Images
            </button>
          {/if}
        </div>
      {/if}
      {#if measuring && !loading && !error}
        {@const walls = measured?.walls.filter((w) => w !== null) ?? []}
        <div class="measure" class:raised={grouped} role="status">
          <div class="modes" role="group" aria-label="Measure with">
            <button class:on={!measureCircle} aria-pressed={!measureCircle} onclick={() => (measureCircle = false)} title="Measure between two points">
              Line
            </button>
            <button
              class:on={measureCircle}
              aria-pressed={measureCircle}
              onclick={() => (measureCircle = true)}
              title="A circle of a set radius, to see what fits in an area"
            >
              Circle
            </button>
          </div>
          {#if measureCircle}
            <label class="radius" title="Radius of the circle">
              R
              <input
                type="number"
                min={MEASURE_RADIUS.min}
                max={MEASURE_RADIUS.max}
                step="1"
                value={settings.measureRadius}
                onchange={(e) => {
                  const value = Number(e.currentTarget.value);
                  const radius = Number.isFinite(value)
                    ? Math.min(MEASURE_RADIUS.max, Math.max(MEASURE_RADIUS.min, value))
                    : settings.measureRadius;
                  e.currentTarget.value = String(radius);
                  settings = { ...settings, measureRadius: radius };
                }}
              />
              mm
            </label>
            {#if measured?.circle}
              {@const r = measured.circle.radius}
              <span class="axes">Ø {length(2 * r)} mm · {area(Math.PI * r * r)}</span>
            {:else}
              <span>Click on the model or the bed to put the circle</span>
            {/if}
          {:else if measured?.distance != null && measured.delta}
            <b>{length(measured.distance)} mm</b>
            <span class="axes">
              <span style:color="#e5534b">X</span>
              {length(measured.delta[0])}
              <span style:color="#5bb86a">Y</span>
              {length(measured.delta[1])}
              <span style:color="#5a8ee0">Z</span>
              {length(measured.delta[2])}
            </span>
          {:else}
            <span>{measured?.points.length === 1 ? 'Click a second point' : 'Click two points on the model'}</span>
          {/if}
          {#if walls.length > 0}
            <span class="axes" title="Wall under each point, from the Thickness action"
              >Wall {walls.map((w) => `${length(w!)} mm`).join(' · ')}</span
            >
          {/if}
          {#if measureCircle ? measured?.circle : (measured?.points.length ?? 0) > 0}
            <button onclick={() => scene?.clearMeasure()} title={measureCircle ? 'Take the circle away' : 'Take the points away'}>Clear</button>
          {/if}
          <button onclick={() => setMeasuring(false)} title="Stop measuring (Esc)">Done</button>
        </div>
      {/if}
      <ViewerTools
        tool={together ? 'model' : tool}
        canHollow={!together}
        canSave={!together && !loading && !error}
        ontool={(next) => (tool = next)}
        onsave={() => (saving = true)}
      />
    </div>

    <ViewerPanel
      {size}
      {scale}
      {uniform}
      onscale={(next) => {
        if (scaleLocked || next.every((f, i) => f === scale[i])) return;
        remember();
        scale = next;
      }}
      {rotation}
      onrotation={turnTo}
      {scaleLocked}
      {rotationLocked}
      onscalelock={(locked) => (scaleLocked = locked)}
      onrotationlock={(locked) => (rotationLocked = locked)}
      onuniform={(next) => (uniform = next)}
      height={modelHeight}
      layerHeight={settings.layerHeight}
      tool={together ? 'model' : tool}
      canHollow={!together}
      {hollowWall}
      {hollowApplied}
      hollowExisting={hollowApplied === null && existing ? { count: existing.cavities.length, wall: existing.wall } : null}
      {hollowBusy}
      {hollowError}
      {hollowResult}
      {showCavities}
      oncavities={(on) => (showCavities = on)}
      {filled}
      onfill={(indices) => {
        remember();
        filled = [...filled, ...indices];
      }}
      onselect={(indices) => (selected = indices)}
      onunfill={() => {
        remember();
        filled = [];
      }}
      onhollowwall={(value) => (settings = { ...settings, hollowWall: value })}
      onapply={() => {
        remember();
        sweepNext = true;
        hollowApplied = hollowWall;
      }}
      onremove={() => {
        remember();
        hollowApplied = null;
        showCavities = true;
        filled = [];
      }}
      segmentSensitivity={settings.segmentSensitivity}
      segmentCreases={settings.segmentCreases}
      segmentClean={settings.segmentClean}
      {segmentApplied}
      {segmentBusy}
      {segmentError}
      {segmentResult}
      onsegmentsensitivity={(value) => (settings = { ...settings, segmentSensitivity: value })}
      onsegmentcreases={(on) => (settings = { ...settings, segmentCreases: on })}
      onsegmentclean={(on) => (settings = { ...settings, segmentClean: on })}
      onsegment={() =>
        (segmentApplied = {
          sensitivity: settings.segmentSensitivity / 100,
          creases: settings.segmentCreases,
          clean: settings.segmentClean,
        })}
      onunsegment={() => (segmentApplied = null)}
      {repairBusy}
      {repairError}
      {repairResult}
      onrepairhighlight={(shell) => scene?.setRepairHighlight(shell)}
      {orientSurvey}
      orientStale={orientSurvey !== null && orientSurvey.for !== orientFor}
      {orientBusy}
      {orientError}
      {orientNow}
      {showOrientSphere}
      {showOrientMap}
      onorientanalyze={analyzeOrientations}
      onorientapply={(down) => turnTo(turnFacingDown(down))}
      onorientsphere={(on) => (showOrientSphere = on)}
      onorientmap={(on) => (showOrientMap = on)}
      onrepaircheck={() => (repairWanted = true)}
      {thicknessBusy}
      {thicknessError}
      {thicknessResult}
      thicknessStale={thickness !== null && thickness.for !== scaleKey}
      minWall={settings.minWall}
      onminwall={(value) => (settings = { ...settings, minWall: value })}
      onthicknesscheck={measureWalls}
      {repairFix}
      {repairFixBusy}
      {repairFixError}
      {repairedShown}
      onrepairfix={() => (repairFixWanted = true)}
      onrepairedshown={(shown) => {
        remember();
        repairedShown = shown;
      }}
      {holes}
      drillDiameter={settings.drillDiameter}
      ondrilldiameter={(value) => (settings = { ...settings, drillDiameter: value })}
      onremovehole={(index) => {
        remember();
        holes = holes.filter((_, i) => i !== index);
        pointedHole = null;
      }}
      onclearholes={() => {
        remember();
        holes = [];
        holesCut = false;
      }}
      {holesCut}
      onholescut={(cut) => {
        remember();
        holesCut = cut;
      }}
      onholehighlight={(index) => (pointedHole = index)}
      poolDeepest={pooling?.deepest ?? null}
      poolStale={pooling !== null && pooling.for !== poolingFor}
      {poolingShown}
      {poolingBusy}
      onfindpools={findPools}
      poolSpots={pooling?.spots ?? []}
      {poolView}
      onpoolview={(view) => (poolView = view)}
      ondrillspot={drillSpot}
      onpoolingshown={(shown) => (poolingShown = shown)}
      {segmentParts}
      segmentMerged={segmentParts.length < (segmentResult?.parts.length ?? 0)}
      onsegmenthighlight={(parts) => scene?.setSegmentHighlight(parts)}
      onmergeparts={(parts) => {
        // All join the first (largest) of them, and so does whatever had joined any of them.
        const into = Math.min(...parts);
        const count = segmentResult?.parts.length ?? 0;
        segmentMerges = Array.from({ length: count }, (_, i) => {
          const now = segmentMerges[i] ?? i;
          return parts.includes(now) ? into : now;
        });
      }}
      onunmerge={() => (segmentMerges = [])}
      {painting}
      {brushPart}
      brushSize={settings.brushSize}
      onpainting={(on) => (painting = on)}
      onbrushpart={(part) => {
        if (part < 0) {
          // A new part, after every part there is.
          const parts = segmentResult?.parts ?? [];
          segmentResult = { parts: [...parts, { volume: 0, triangles: 0 }] };
          brushPart = parts.length;
        } else {
          brushPart = part;
        }
      }}
      onbrushsize={(value) => (settings = { ...settings, brushSize: value })}
      {split}
      {splitDistance}
      splitMax={Math.max(10, Math.round(Math.hypot(...(size ?? [100, 100, 100]).map((v, i) => v * scale[i]))))}
      {splitSolo}
      {splitBusy}
      {splitOpen}
      {splitMoved}
      {splitCurved}
      {splitError}
      onsplit={openSplit}
      onbordercuts={cutAtBorders}
      {segmentMode}
      onsegmentmode={(mode) => (segmentMode = mode)}
      cut={{
        cuts,
        picked: pickedCut,
        drawing: drawingCut,
        placing: placingPin,
        hint: cutHint,
        gizmo: cutGizmo,
        printer: settings.cutPrinter,
        clearance: settings.cutClearance,
        gap: settings.cutGap,
        busy: cutBusy,
        error: cutError,
        result: cutResult,
        stale: cutResult !== null && cutResult.for !== cutKey,
      }}
      cutActions={{
        ondraw: (on) => {
          if (on) setMeasuring(false);
          drawingCut = on;
          placingPin = false;
          cutHint = null;
        },
        onplace: (on) => {
          if (on) setMeasuring(false);
          placingPin = on;
          drawingCut = false;
        },
        onpick: (id) => {
          pickedCut = id;
          placingPin = false;
        },
        onchange: changeCut,
        ondelete: deleteCut,
        ongizmo: (mode) => (cutGizmo = mode),
        onprinter: (printer) =>
          (settings = { ...settings, cutPrinter: printer, cutClearance: PRINTER_CLEARANCE[printer] }),
        onclearance: (value) => (settings = { ...settings, cutClearance: value }),
        ongap: (value) => (settings = { ...settings, cutGap: value }),
        onbuild: buildPieces,
      }}
      onsplitdistance={(value) => (splitDistance = value)}
      onsplitsolo={(part) => (splitSolo = part)}
      width={settings.panelWidth}
      onwidth={(panelWidth) => (settings = { ...settings, panelWidth })}
      {layer}
      count={loading || error ? 0 : layerCount}
      onlayerheight={setLayerHeight}
    />

    {#snippet guide(name: string, index: number, remove: (name: string) => void)}
      <div class="guide">
        <button class="guide-image" onclick={() => (zoomed = index)} title="Guide image: click to enlarge">
          <img src={imageUrl(name)} alt="Guide {index + 1}" draggable="false" />
        </button>
        <button class="guide-remove" onclick={() => remove(name)} title="Remove this guide image">×</button>
      </div>
    {/snippet}

    {#if showSide}
      <!-- Guide images of the group and of the part on screen. -->
      <aside
        class="part-list"
        style:--group={grouped && group ? groupColor(group.id) : 'var(--accent)'}
        aria-label="Guide images"
      >
        {#if grouped && group}
          {#each groupImages as name, i (name)}
            {@render guide(name, i, removeImage)}
          {/each}
          <button class="add-guide" onclick={addImages} title="Pick pictures to guide assembly of the whole group">
            + Group images
          </button>
        {/if}
        {#if !together}
          {#if grouped}
            <span class="side-label">This part</span>
          {/if}
          {#each ownImages as name, i (name)}
            {@render guide(name, (grouped ? groupImages.length : 0) + i, removeOwnImage)}
          {/each}
          <button class="add-guide" onclick={addOwnImages} title="Pick pictures for this model only">
            + {grouped ? 'Part' : 'Guide'} images
          </button>
        {/if}
      </aside>
    {/if}
  </div>

  {#if saving}
    <SaveDialog
      name={current.name}
      changes={saveChanges}
      overReason={saveOverReason}
      onsave={save}
      cuts={cutPlan.cuts.length}
      onsaveparts={saveCut}
      onclose={() => (saving = false)}
    />
  {/if}

  {#if zoomed !== null && guides[zoomed]}
    <div class="zoom" role="presentation" onclick={() => (zoomed = null)}>
      <img src={imageUrl(guides[zoomed])} alt="Guide {zoomed + 1}" />
      {#if guides.length > 1}
        <button
          class="zoom-nav prev"
          onclick={(e) => {
            e.stopPropagation();
            zoomStep(-1);
          }}
          title="Previous image (←)">‹</button
        >
        <button
          class="zoom-nav next"
          onclick={(e) => {
            e.stopPropagation();
            zoomStep(1);
          }}
          title="Next image (→)">›</button
        >
        <span class="zoom-count">{zoomed + 1} / {guides.length}</span>
      {/if}
    </div>
  {/if}

  <footer>
    {#if triangles}
      <span>{triangles.toLocaleString()} triangles</span>
    {/if}
    {#if hasSupports}
      <label class="toggle" title="Show supports (S)">
        <input type="checkbox" bind:checked={showSupports} />
        Supports
      </label>
    {/if}
    <span class="hint">
      Drag to rotate · Scroll to zoom · Right-drag to pan · F to frame · ↑/↓ layers · M measure · {modKey}Z undo{parts.length > 1
        ? ' · ←/→ parts · A all parts'
        : ''}{hasSupports ? ' · S supports' : ''}
    </span>
  </footer>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 10;
    display: grid;
    grid-template-rows: 44px minmax(0, 1fr) 36px;
    background: var(--bg);
  }

  header,
  footer {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 14px;
    background: var(--panel);
    border-color: var(--border);
    border-style: solid;
    border-width: 0;
  }

  header {
    border-bottom-width: 1px;
  }

  footer {
    border-top-width: 1px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }

  .title {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 10px;
    align-items: baseline;
    white-space: nowrap;
    overflow: hidden;
  }

  .tags {
    flex: 0 1 auto;
    min-width: 0;
    max-width: 40%;
  }

  .path {
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .body {
    display: flex;
    min-height: 0;
  }

  .stage {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }

  canvas {
    display: block;
    width: 100%;
    height: 100%;
  }

  .measure {
    position: absolute;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: calc(100% - 140px);
    padding: 6px 6px 6px 12px;
    border-radius: 10px;
    background: color-mix(in srgb, var(--panel) 80%, transparent);
    border: 1px solid color-mix(in srgb, #22d3ee 60%, transparent);
    backdrop-filter: blur(6px);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .measure.raised {
    bottom: 112px;
  }

  .measure b {
    font-size: 14px;
    color: #22d3ee;
  }

  .measure .axes {
    color: var(--muted);
  }

  .measure button {
    padding: 2px 8px;
    font-size: 11px;
  }

  .measure .modes {
    display: flex;
  }

  .measure .modes button:first-child {
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
  }

  .measure .modes button:last-child {
    border-top-left-radius: 0;
    border-bottom-left-radius: 0;
    margin-left: -1px;
  }

  .measure .modes button.on {
    border-color: #22d3ee;
    color: #22d3ee;
    position: relative;
  }

  .measure .radius {
    display: flex;
    align-items: center;
    gap: 4px;
    color: var(--muted);
  }

  .measure .radius input {
    width: 56px;
    padding: 1px 4px;
    font-size: 12px;
  }

  .center {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    color: var(--muted);
    pointer-events: none;
  }

  .center progress {
    width: 220px;
  }

  .error {
    color: var(--danger);
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--text);
    cursor: pointer;
  }

  .toggle input {
    margin: 0;
  }

  .hint {
    margin-left: auto;
  }

  .parts {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-left: 8px;
    border-left: 3px solid var(--group);
  }

  .parts button {
    padding: 2px 8px;
  }

  .part-label {
    max-width: 180px;
    padding: 0 4px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-variant-numeric: tabular-nums;
  }

  .part-list {
    width: 132px;
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px;
    overflow-y: auto;
    border-left: 1px solid var(--border);
    background: var(--panel);
  }

  .part-list button {
    flex: none;
    border-radius: 6px;
  }

  .add-guide {
    padding: 4px 6px;
    font-size: 12px;
  }

  /* The group's parts, floating at the foot of the scene like the actions on top. */
  .parts-bar {
    position: absolute;
    left: 50%;
    bottom: 12px;
    transform: translateX(-50%);
    display: flex;
    align-items: stretch;
    gap: 4px;
    max-width: calc(100% - 180px);
    padding: 4px;
    border-radius: 10px;
    border: 1px solid color-mix(in srgb, var(--border) 70%, transparent);
    border-left: 3px solid var(--group);
    background: color-mix(in srgb, var(--panel) 65%, transparent);
    backdrop-filter: blur(6px);
  }

  .parts-bar button {
    flex: none;
    border-radius: 7px;
    border-color: transparent;
    background: transparent;
    color: var(--muted);
  }

  .parts-bar button:hover {
    color: var(--text);
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }

  .parts-bar button.active {
    color: var(--text);
    border-color: var(--group);
    background: color-mix(in srgb, var(--group) 18%, transparent);
  }

  .strip {
    display: flex;
    gap: 4px;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: thin;
  }

  .all {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-width: 60px;
    font-size: 11px;
  }

  .all b {
    font-size: 18px;
    color: var(--group);
  }

  .parts-bar .add {
    padding: 4px 8px;
    font-size: 11px;
    border: 1px dashed var(--border);
  }

  .add-guide {
    border-style: dashed;
    color: var(--muted);
  }

  .side-label {
    margin-top: 4px;
    font-size: 11px;
    color: var(--muted);
  }

  .guide {
    position: relative;
    flex: none;
  }

  .guide-image {
    width: 100%;
    padding: 0;
    overflow: hidden;
    background: var(--card);
    cursor: zoom-in;
  }

  .guide-image img {
    display: block;
    width: 100%;
    max-height: 110px;
    object-fit: contain;
  }

  .part-list .guide-remove {
    position: absolute;
    top: 3px;
    right: 3px;
    width: 18px;
    height: 18px;
    padding: 0;
    border-radius: 9px;
    font-size: 12px;
    line-height: 16px;
    color: #fff;
    background: #0009;
    visibility: hidden;
  }

  .guide:hover .guide-remove {
    visibility: visible;
  }

  .zoom {
    position: fixed;
    inset: 0;
    z-index: 30;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    background: #000c;
    cursor: zoom-out;
  }

  .zoom img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  .zoom-nav {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    padding: 8px 14px;
    font-size: 24px;
    color: #fff;
    background: #0006;
    border-color: #fff3;
  }

  .zoom-nav.prev {
    left: 16px;
  }

  .zoom-nav.next {
    right: 16px;
  }

  .zoom-count {
    position: absolute;
    bottom: 14px;
    color: #fffc;
    font-size: 12px;
  }

  .part {
    display: flex;
    flex-direction: column;
    gap: 3px;
    width: 76px;
    padding: 4px;
    text-align: left;
  }

  .part .thumb {
    position: relative;
    height: 56px;
    border-radius: 4px;
    background: var(--card);
    overflow: hidden;
  }

  .part img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .part-name {
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* In "all parts", the part's color in the scene. */
  .swatch {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    box-shadow: 0 0 0 1px #0003;
  }
</style>
