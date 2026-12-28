// three.js scene for the viewer: Z up, model resting on a build plate grid,
// flat shading, orbit controls, rendering only when something changes.

import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { TransformControls } from 'three/examples/jsm/controls/TransformControls.js';
import type { MeshData } from './meshData';
import { TriangleGrid } from './triangleGrid';
import { FILM, pool, type Pooling, type PoolSpot } from './pooling';
import type { Survey } from './orient';
import { borderCuts, type BorderCut } from './borderCuts';
import { sectionLoops, type SectionLoop } from './section';

/** Same viewing direction as the CPU thumbnails, so the first view matches. */
const VIEW_DIR = new THREE.Vector3(0.62, -1, 0.72).normalize();
const FOV = 35;
/**
 * Field of view of the flat (2D) view: so narrow, from so far, that sizes barely
 * change with depth (0.4% across the model), like an orthographic view, while the
 * picking, knife and gizmos keep working with the one perspective camera.
 */
const FLAT_FOV = 0.5;

/** Straight views along an axis, as Blender's: top and bottom along Z, front and back along Y, right and left along X. */
export type AxisView = 'top' | 'bottom' | 'front' | 'back' | 'right' | 'left';
/** Where the camera sits from the target for each view; a hair off Z, so the orbit's up stays defined. */
const AXIS_DIR: Record<AxisView, THREE.Vector3> = {
  top: new THREE.Vector3(0, -1e-3, 1).normalize(),
  bottom: new THREE.Vector3(0, -1e-3, -1).normalize(),
  front: new THREE.Vector3(0, -1, 0),
  back: new THREE.Vector3(0, 1, 0),
  right: new THREE.Vector3(1, 0, 0),
  left: new THREE.Vector3(-1, 0, 0),
};

export class ModelScene {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(FOV, 1, 0.1, 1000);
  /** The axis the camera looks straight along, until turned by hand, and who hears of changes. */
  private axisView: AxisView | null = null;
  private onview: ((view: AxisView | null, flat: boolean) => void) | null = null;
  private controls: OrbitControls;
  private model: THREE.Group | null = null;
  private supports: THREE.Mesh[] = [];
  private showSupports = true;
  private bed: THREE.GridHelper | null = null;
  /** Bounds of the parts as they lie in the file. */
  private fileBox = new THREE.Box3();
  /** Scale preview per axis; the file is never changed. */
  private scale = new THREE.Vector3(1, 1, 1);
  private resize: ResizeObserver;
  private frameRequest = 0;
  private height = 0;
  private radius = 1;
  /** Layer preview: keeps what lies below the plane, in world coordinates. */
  private clip = new THREE.Plane(new THREE.Vector3(0, 0, -1), OFF);
  /** Height of the layer preview cut, or null when whole. */
  private cut: number | null = null;
  /** Section at the cut, drawn where the stencil says the cut plane is inside the model. */
  private cap: THREE.Mesh;
  /** Inner wall of the hollowing preview, inside the model. */
  private hollow: THREE.Mesh | null = null;
  /** The whole inner wall as received and its triangles per cavity, to rebuild it when cavities are filled. */
  private hollowData: { data: MeshData; cavities: number[] } | null = null;
  /** Cavities filled back to solid, by index. */
  private filled = new Set<number>();
  /**
   * The model's own cavity walls (it was saved hollow), runs of its triangles, and
   * its positions as loaded, kept while the walls of filled cavities are folded away.
   */
  private existing: { start: number; count: number }[] | null = null;
  private bodyPositions: Float32Array | null = null;
  /** Runs of triangles of the cavities on screen, in the order of the inner wall. */
  private runs: Run[] = [];
  /** Cavities picked to fill; the others are dimmed. Null when not picking. */
  private selected: Set<number> | null = null;
  /** Depth of liquid over each corner of the cavity walls, painted on them instead of the cavities' colors. */
  private pooling: Float32Array | null = null;
  /** The model see-through, with each cavity of the hollowing in its color. */
  private xray = false;
  /** The model's own mesh when it is a single part, to paint its segments on. */
  private body: THREE.Mesh | null = null;
  /** The check of the Repair action: shell and flags of each triangle of `body`, and lines on its problem edges. */
  private repair: { shells: Uint16Array; flags: Uint8Array; lines: THREE.Group } | null = null;
  private showRepair = false;
  /** The shell brought out in the Repair action, the others see-through, and the box around it. */
  private repairShell: number | null = null;
  private repairBox: THREE.Box3Helper | null = null;
  /** The body wears the Repair action's colors. */
  private repairPainted = false;
  /** Drilling holes: clicks on the model drill one `diameter` mm wide, reaching cavities up to `depth` mm in. */
  private drill: { diameter: number; depth: number; onhole: (hole: Hole) => void } | null = null;
  private drillDownAt: { x: number; y: number } | null = null;
  private drillAt: { x: number; y: number } | null = null;
  private drillFrame = 0;
  /** The holes drilled, in the model's coordinates, and the one brought out. */
  private holes: THREE.Group | null = null;
  /** Holes cut through the model and its cavity walls on screen, rather than marked. */
  private holesCut = false;
  /** Where the holes are cut, shared by the model's and the cavity walls' shaders. */
  private holeUniforms = {
    holeCount: { value: 0 },
    holeAt: { value: Array.from({ length: MAX_CUT_HOLES }, () => new THREE.Vector3()) },
    holeDir: { value: Array.from({ length: MAX_CUT_HOLES }, () => new THREE.Vector3()) },
    holeSize: { value: Array.from({ length: MAX_CUT_HOLES }, () => new THREE.Vector3()) },
  };
  /** The Orient action's sphere around the model, colored by how each side does facing the plate. */
  private orientSphere: THREE.Mesh | null = null;
  /** Called with the side clicked on the sphere, in the scaled model's frame. */
  private orientPick: ((down: [number, number, number]) => void) | null = null;
  private orientDownAt: { x: number; y: number } | null = null;
  /** The body wears the Orient action's map of supports, islands and cups. */
  private orientPainted = false;
  /** The wall under each triangle (`thickness/...`), and whether its map is painted on the model. */
  private walls: Float32Array | null = null;
  private thicknessPainted = false;
  /** Measuring: clicks put points on the surface, in the model's coordinates so they turn with it. */
  private measure: { points: THREE.Vector3[]; onchange: (measure: Measure | null) => void } | null = null;
  /** The ruler draws a circle instead: flat, its centre on the bed's axes (world), with arrows to move it. */
  private circleMode = false;
  private circle: THREE.Vector3 | null = null;
  private circleRadius = 10;
  private circleGizmo: TransformControls;
  private circleHandle = new THREE.Object3D();
  private measureDownAt: { x: number; y: number } | null = null;
  private measureMarks: THREE.Group | null = null;
  /** The model as repaired for the view, shown in its place in the Repair action. */
  private repaired: THREE.Mesh | null = null;
  private showRepaired = false;
  /** Part of each triangle of `body`, from the segmentation preview. */
  private segments: Uint16Array | null = null;
  private showSegments = false;
  /** The parts of the segmentation brought out (by the part they were merged into); the others dim. Null: all alike. */
  private bright: Set<number> | null = null;
  /** The part each part of the segmentation was merged into (itself when not merged). */
  private merged: number[] = [];
  /** Paint brush over the segmentation: radius in mm, the part it paints, and a call when a stroke ends. */
  private brush: { radius: number; part: number; onstroke: () => void } | null = null;
  /** Circle under the pointer showing the brush. */
  private ring: THREE.Mesh;
  /** A left-button stroke of the brush is under way. */
  private stroking = false;
  private brushAt: { x: number; y: number } | null = null;
  private brushFrame = 0;
  /** Triangles of `body` by place, built when the brush first needs it. */
  private triangleGrid: TriangleGrid | null = null;
  /** One pixel of depth under the pointer, to find the surface without casting rays at every triangle. */
  private pick = {
    target: new THREE.WebGLRenderTarget(1, 1),
    material: new THREE.MeshDepthMaterial({ depthPacking: THREE.RGBADepthPacking, side: THREE.DoubleSide }),
    pixel: new Uint8Array(4),
  };
  /**
   * The parts of the segmentation shown apart: one mesh per part (sharing the
   * model's positions), moved out from the centre by `distance` mm; `solo` shows one.
   */
  private split: {
    distance: number;
    solo: number | null;
    group: THREE.Group;
    parts: Map<number, { mesh: THREE.Mesh; direction: THREE.Vector3; cap: THREE.Mesh | null }>;
    radius: number;
    /** The parts have positions of their own (the pieces of the Cut mode). */
    own: boolean;
  } | null = null;
  /** Animation frame of the parts moving apart or together, or 0. */
  private splitFrame = 0;
  /**
   * Pieces of the Cut mode (9 floats per triangle each, in the file's coordinates),
   * shown apart instead of the segment parts while set.
   */
  private pieces: Float32Array[] | null = null;
  /** Planes of the Cut mode, in the file's coordinates, drawn in `cutGroup` with their discs and sections. */
  private cuts: SceneCut[] = [];
  private selectedCut: number | null = null;
  private onCutMove: ((id: number, origin: Triple, normal: Triple) => void) | null = null;
  private cutGroup = new THREE.Group();
  /** Section of each cut's plane with the model, in the file's coordinates, by the plane it was worked out for. */
  private sections = new Map<number, { key: string; loops: SectionLoop[] }>();
  /** Arrows (or rings) on the plane picked, moving `cutHandle`. */
  private cutGizmo: TransformControls;
  private cutHandle = new THREE.Object3D();
  private cutFrame = 0;
  /** Drawing a cut: a line dragged across the model, from `knifeFrom` (device coordinates). */
  private knife: ((cut: KnifeCut | null) => void) | null = null;
  private knifeFrom: THREE.Vector2 | null = null;
  private knifeLine: THREE.Line;
  /** Putting the picked cut's pin: a click on its plane, from `placeFrom` (pixels). */
  private placer: ((at: Triple) => void) | null = null;
  private placeFrom: THREE.Vector2 | null = null;
  /** Turn of the model on screen, about its centre; the file is never changed. */
  private rotation = new THREE.Quaternion();
  /** Rings to turn the model with the pointer, on `pivot` at the model's centre. */
  private gizmo: TransformControls;
  private pivot = new THREE.Object3D();
  /** Called with the height of the model above the bed whenever it is placed. */
  onHeight: ((height: number) => void) | null = null;
  /** Called with the turn in degrees (X, Y, Z, applied in that order) after the rings turn the model. */
  onRotate: ((degrees: [number, number, number]) => void) | null = null;

  constructor(private canvas: HTMLCanvasElement) {
    // The stencil fills the section of the layer preview.
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, stencil: true });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    this.renderer.localClippingEnabled = true;

    // Must be set before the controls read it.
    this.camera.up.set(0, 0, 1);
    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.enableDamping = true;
    this.controls.screenSpacePanning = true;
    this.controls.addEventListener('change', () => this.requestRender());
    // Turned by hand, the view is no longer straight along an axis.
    this.controls.addEventListener('start', () => {
      if (this.axisView === null) return;
      this.axisView = null;
      this.onview?.(null, this.camera.fov === FLAT_FOV);
    });

    const sky = new THREE.HemisphereLight(0xffffff, 0x445066, 1.4);
    sky.position.set(0, 0, 1);
    // Key light rides with the camera so the visible side is always lit.
    const key = new THREE.DirectionalLight(0xffffff, 1.6);
    key.position.set(-0.4, 0.6, 1);
    this.camera.add(key);
    this.scene.add(sky, this.camera);

    this.cap = new THREE.Mesh(
      new THREE.PlaneGeometry(1, 1),
      new THREE.MeshStandardMaterial({
        color: 0x6fa8dc,
        roughness: 0.8,
        side: THREE.DoubleSide,
        stencilWrite: true,
        stencilRef: 1,
        stencilFuncMask: 1,
        stencilFunc: THREE.EqualStencilFunc,
      }),
    );
    // After the model and the stencil passes that mark the section.
    this.cap.renderOrder = 2;
    this.cap.visible = false;
    this.scene.add(this.cap);

    this.ring = new THREE.Mesh(
      new THREE.RingGeometry(0.92, 1, 48),
      new THREE.MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.85, depthTest: false }),
    );
    this.ring.renderOrder = 3;
    this.ring.visible = false;
    this.scene.add(this.ring);

    this.gizmo = new TransformControls(this.camera, canvas);
    this.gizmo.setMode('rotate');
    this.gizmo.setSpace('world');
    this.gizmo.enabled = false;
    this.gizmo.getHelper().visible = false;
    // Turning by the rings, not orbiting the camera.
    this.gizmo.addEventListener('dragging-changed', (e) => {
      this.controls.enabled = !e.value;
      if (!e.value) this.turned();
    });
    this.gizmo.addEventListener('objectChange', () => this.turning());
    this.gizmo.addEventListener('change', () => this.requestRender());
    this.scene.add(this.pivot, this.gizmo.getHelper());

    this.cutGizmo = new TransformControls(this.camera, canvas);
    this.cutGizmo.setSpace('local');
    this.cutGizmo.enabled = false;
    this.cutGizmo.getHelper().visible = false;
    this.cutGizmo.addEventListener('dragging-changed', (e) => {
      this.controls.enabled = !e.value;
      if (!e.value) this.cutMoved();
    });
    this.cutGizmo.addEventListener('objectChange', () => this.cutMoving());
    this.cutGizmo.addEventListener('change', () => this.requestRender());
    this.knifeLine = new THREE.Line(
      new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(), new THREE.Vector3()]),
      new THREE.LineBasicMaterial({ color: CUT_COLOR, depthTest: false, transparent: true }),
    );
    this.knifeLine.renderOrder = 5;
    this.knifeLine.frustumCulled = false;
    this.knifeLine.visible = false;
    this.scene.add(this.cutHandle, this.cutGizmo.getHelper(), this.cutGroup, this.knifeLine);
    this.circleGizmo = new TransformControls(this.camera, canvas);
    this.circleGizmo.enabled = false;
    this.circleGizmo.getHelper().visible = false;
    this.circleGizmo.addEventListener('dragging-changed', (e) => (this.controls.enabled = !e.value));
    this.circleGizmo.addEventListener('objectChange', () => {
      this.circle = this.circleHandle.position.clone();
      this.placeMeasure();
    });
    this.circleGizmo.addEventListener('change', () => this.requestRender());
    this.scene.add(this.circleHandle, this.circleGizmo.getHelper());
    this.pick.material.clippingPlanes = [this.clip];
    canvas.addEventListener('pointermove', this.brushMove);
    canvas.addEventListener('pointerdown', this.brushDown);
    canvas.addEventListener('pointerup', this.brushUp);
    canvas.addEventListener('pointerleave', this.brushLeave);
    canvas.addEventListener('pointermove', this.drillMove);
    canvas.addEventListener('pointerdown', this.drillDown);
    canvas.addEventListener('pointerup', this.drillUp);
    canvas.addEventListener('pointerleave', this.drillLeave);
    canvas.addEventListener('pointerdown', this.orientDown);
    canvas.addEventListener('pointerup', this.orientUp);
    canvas.addEventListener('pointerdown', this.measureDown);
    canvas.addEventListener('pointerup', this.measureUp);
    canvas.addEventListener('pointerdown', this.knifeDown);
    canvas.addEventListener('pointermove', this.knifeMove);
    canvas.addEventListener('pointerup', this.knifeUp);
    canvas.addEventListener('pointerdown', this.placeDown);
    canvas.addEventListener('pointerup', this.placeUp);

    this.resize = new ResizeObserver(() => this.fitCanvas());
    this.resize.observe(canvas.parentElement ?? canvas);
    this.fitCanvas();
  }

  setMesh(data: MeshData) {
    this.setParts([{ data }]);
  }

  /**
   * Shows several meshes in their own coordinates, e.g. the parts of a group, each
   * in its color. They rest on the bed together, centred as a whole.
   */
  setParts(parts: { data: MeshData; color?: string }[]) {
    this.clearModel();
    if (parts.length === 0) return;
    // Bounds come from Rust; scanning millions of vertices again here is wasted time.
    const box = new THREE.Box3();
    // Supports reach the plate, so they set where the bed is.
    for (const mesh of parts.flatMap(({ data }) => (data.supports ? [data, data.supports] : [data]))) {
      box.union(new THREE.Box3(new THREE.Vector3(...mesh.min), new THREE.Vector3(...mesh.max)));
    }
    this.fileBox = box;
    // Each model starts whole, unturned and at its own size.
    this.scale.set(1, 1, 1);
    this.rotation.identity();
    this.cut = null;
    this.xray = false;
    this.segments = null;

    this.model = new THREE.Group();
    for (const { data, color } of parts) {
      const mesh = meshOf(data, color ?? 0x8fa1bd, this.clip);
      this.model.add(mesh);
      this.body = parts.length === 1 ? mesh : null;
      if (this.body) cutHoles(this.body.material as THREE.Material, this.holeUniforms);
      this.triangleGrid = null;
      if (data.supports) {
        const supports = meshOf(data.supports, 0xc4cad4, this.clip);
        supports.visible = this.showSupports;
        this.supports.push(supports);
        this.model.add(supports);
      }
    }
    this.scene.add(this.model);
    this.place();
    this.frame();
  }

  /** Scales the model on screen by a factor per axis, resting on the bed. */
  setScale(x: number, y: number, z: number) {
    this.scale.set(x, y, z);
    this.place();
    this.requestRender();
  }

  /**
   * Turns the model by `degrees` about X, Y and Z (in that order) and rests it on
   * the bed again.
   */
  setRotation(degrees: [number, number, number]) {
    const next = new THREE.Quaternion().setFromEuler(
      new THREE.Euler(...(degrees.map((d) => THREE.MathUtils.degToRad(d)) as [number, number, number]), 'XYZ'),
    );
    if (next.angleTo(this.rotation) < 1e-6) return;
    this.rotation.copy(next);
    this.place();
    this.requestRender();
  }

  /** Shows the rings that turn the model with the pointer. */
  setRotationGizmo(visible: boolean) {
    const on = visible && this.model !== null;
    this.gizmo.enabled = on;
    this.gizmo.getHelper().visible = on;
    if (on) this.gizmo.attach(this.pivot);
    else this.gizmo.detach();
    this.requestRender();
  }

  /** While the rings turn: the model follows the pivot, its centre staying put. */
  private turning() {
    if (!this.model) return;
    this.model.quaternion.copy(this.pivot.quaternion);
    const centre = this.fileBox.getCenter(new THREE.Vector3()).multiply(this.scale).applyQuaternion(this.pivot.quaternion);
    this.model.position.copy(this.pivot.position).sub(centre);
    this.placeMeasure();
    this.placeCuts();
    this.requestRender();
  }

  /** After the rings turn: rest the model on the bed again and report the angles. */
  private turned() {
    this.rotation.copy(this.pivot.quaternion);
    this.place();
    const euler = new THREE.Euler().setFromQuaternion(this.rotation, 'XYZ');
    const degrees = euler.toArray().slice(0, 3).map((r) => Math.round(THREE.MathUtils.radToDeg(r as number) * 10) / 10);
    this.onRotate?.(degrees as [number, number, number]);
  }

  /**
   * Bounds of the model turned and scaled, before it is moved onto the bed. Turned,
   * the corners of the file's box would leave it floating, so every corner of every
   * triangle is measured.
   */
  private turnedBounds(): THREE.Box3 {
    const box = this.fileBox.clone();
    box.min.multiply(this.scale);
    box.max.multiply(this.scale);
    if (!this.model || this.rotation.angleTo(new THREE.Quaternion()) < 1e-9) return box;
    const e = new THREE.Matrix4().compose(new THREE.Vector3(), this.rotation, this.scale).elements;
    const min = [Infinity, Infinity, Infinity];
    const max = [-Infinity, -Infinity, -Infinity];
    const parts = this.model.children.filter((c) => c !== this.hollow) as THREE.Mesh[];
    for (const mesh of parts) {
      const p = mesh.geometry.getAttribute('position').array as Float32Array;
      for (let i = 0; i < p.length; i += 3) {
        const [x, y, z] = [p[i], p[i + 1], p[i + 2]];
        for (let a = 0; a < 3; a++) {
          const v = e[a] * x + e[4 + a] * y + e[8 + a] * z;
          if (v < min[a]) min[a] = v;
          if (v > max[a]) max[a] = v;
        }
      }
    }
    return new THREE.Box3(new THREE.Vector3(...min), new THREE.Vector3(...max));
  }

  /** Rests the model on the bed, centred, at the current turn and scale. */
  private place() {
    if (!this.model) return;
    this.model.quaternion.copy(this.rotation);
    this.model.scale.copy(this.scale);
    const turned = this.turnedBounds();
    const size = turned.getSize(new THREE.Vector3());
    this.model.position.set(-(turned.min.x + turned.max.x) / 2, -(turned.min.y + turned.max.y) / 2, -turned.min.z);
    // The rings sit at the model's centre, turned as it is.
    this.pivot.position.set(0, 0, size.z / 2);
    this.pivot.quaternion.copy(this.rotation);

    if (this.bed) {
      this.scene.remove(this.bed);
      this.bed.dispose();
    }
    // 10 mm grid squares, comfortably larger than the footprint.
    const span = Math.max(20, Math.ceil((Math.max(size.x, size.y) * 1.6) / 10) * 10);
    this.bed = new THREE.GridHelper(span, span / 10, 0x7a8599, 0x4a5262);
    this.bed.rotateX(Math.PI / 2);
    const bedMaterial = this.bed.material as THREE.Material;
    bedMaterial.transparent = true;
    bedMaterial.opacity = 0.45;
    this.scene.add(this.bed);

    this.height = size.z;
    this.placeOrientSphere(size.z);
    this.placeMeasure();
    this.placeCuts();
    this.radius = Math.max(size.length() / 2, 1);
    // Only drawn where the model is, so it just has to cover it.
    this.cap.scale.setScalar(this.radius * 4);
    this.setLayer(this.cut);
    this.onHeight?.(this.height);
  }

  /**
   * Layer preview: hides the model above `z` mm over the bed and fills the cut;
   * null shows it whole.
   */
  setLayer(z: number | null) {
    this.cut = z;
    const on = z !== null && z < this.height;
    this.clip.constant = on ? z : OFF;
    this.cap.visible = on;
    if (on) this.cap.position.z = z;
    this.showSections();
    this.requestRender();
  }

  /**
   * The section passes cost a second draw of the model, so they run only while
   * cutting. Walls of cavities the model already has are in the model itself: drawn
   * again as the hollowing they would cross the section twice and fill the cavities.
   */
  private showSections() {
    for (const mesh of this.model?.children ?? []) {
      const twice = mesh === this.hollow && this.existing !== null;
      for (const pass of mesh.children) pass.visible = this.cap.visible && !twice;
    }
  }

  /**
   * Hollowing preview: draws the inner wall inside the model, in the file's
   * coordinates like the model; null removes it. The layer preview shows the walls.
   */
  setHollow(data: MeshData | null, cavities: number[] = []) {
    this.hollowData = data && data.triangles > 0 ? { data, cavities } : null;
    this.filled = new Set();
    this.buildHollow();
  }

  /** Dims the cavities left out of `indices`, while picking which to fill; null shows all alike. */
  setSelected(indices: number[] | null) {
    this.selected = indices ? new Set(indices) : null;
    if (!this.hollow) return;
    const triangles = this.runs.reduce((n, r) => n + r.triangles, 0);
    if (!this.pooling) this.hollow.geometry.setAttribute('color', cavityColors(triangles, this.runs, this.selected));
    this.requestRender();
  }

  /**
   * Works out where liquid would pool in the cavities with the model turned as it
   * is now, draining through `holes`, and paints it on their walls (`setPooling`).
   */
  computePooling(holes: Hole[]): Pooling | null {
    if (!this.hollow || !this.model) return null;
    this.model.updateWorldMatrix(true, true);
    const drains = holes
      .filter((h) => h.cavity !== null)
      .map((h) => ({
        at: [0, 1, 2].map((a) => h.at[a] + h.dir[a] * h.length) as [number, number, number],
        radius: h.diameter / 2 + HOLE_INTO_CAVITY,
      }));
    const positions = this.hollow.geometry.getAttribute('position').array as Float32Array;
    const result = pool(positions, this.runs, this.hollow.matrixWorld.elements, drains);
    this.setPooling(result.depths);
    return result;
  }

  /**
   * Paints pooled liquid on the cavity walls, seen through the model: its depth
   * (`depth`), or how much a hole at each point would let out (`impact`, red where a
   * hole does most). Null brings the cavities' colors back.
   */
  setPooling(values: Float32Array | null, kind: 'depth' | 'impact' = 'depth') {
    const depths = values;
    this.pooling = depths;
    if (!this.hollow) return;
    const triangles = this.runs.reduce((n, r) => n + r.triangles, 0);
    const on = depths !== null && depths.length === triangles * 3;
    this.hollow.geometry.setAttribute(
      'color',
      on ? (kind === 'impact' ? impactColors(depths) : poolColors(depths)) : cavityColors(triangles, this.runs, this.selected),
    );
    // The rest fades further, so the pools stand out.
    for (const mesh of [this.body, ...this.supports]) {
      const material = mesh?.material as THREE.MeshStandardMaterial | undefined;
      if (material?.transparent) material.opacity = on ? 0.08 : 0.18;
    }
    this.requestRender();
  }

  /**
   * A hole `diameter` mm wide draining `spot`: straight from the nearest point of the
   * model's surface to the bottom of the pool, in the model's coordinates.
   */
  holeTo(spot: PoolSpot, diameter: number): Hole | null {
    const body = this.body;
    if (!body) return null;
    const positions = body.geometry.getAttribute('position').array as Float32Array;
    this.triangleGrid ??= new TriangleGrid(positions);
    const scale = this.scale.toArray() as [number, number, number];
    const c = new THREE.Vector3();
    let best: THREE.Vector3 | null = null;
    let bestDistance = Infinity;
    for (let reach = 2; reach <= 64 && !best; reach *= 2) {
      this.triangleGrid.near(spot.at, reach, scale, (t) => {
        c.set(
          (positions[t * 9] + positions[t * 9 + 3] + positions[t * 9 + 6]) / 3,
          (positions[t * 9 + 1] + positions[t * 9 + 4] + positions[t * 9 + 7]) / 3,
          (positions[t * 9 + 2] + positions[t * 9 + 5] + positions[t * 9 + 8]) / 3,
        );
        const d = Math.hypot(
          (c.x - spot.at[0]) * scale[0],
          (c.y - spot.at[1]) * scale[1],
          (c.z - spot.at[2]) * scale[2],
        );
        if (d < bestDistance) [bestDistance, best] = [d, c.clone()];
      });
    }
    if (!best) return null;
    const at = best as THREE.Vector3;
    const toSpot = new THREE.Vector3(...spot.at).sub(at);
    const dir = toSpot.clone().normalize();
    return {
      at: at.toArray() as [number, number, number],
      dir: dir.toArray() as [number, number, number],
      length: toSpot.length() + HOLE_INTO_CAVITY,
      diameter,
      cavity: spot.cavity,
    };
  }

  /** Fills the cavities of the hollowing at `indices` back to solid; the rest stay hollow. */
  setFilled(indices: number[]) {
    this.filled = new Set(indices);
    this.buildHollow();
    this.foldFilledWalls();
  }

  /**
   * Tells which of the model's triangles are the walls of cavities it already has
   * (runs, in the order of `setHollow`'s cavities), so filling one folds its wall
   * away in the model too; null when it has none.
   */
  setExistingCavities(runs: { start: number; count: number }[] | null) {
    this.existing = runs;
    this.foldFilledWalls();
    this.showSections();
  }

  /** Folds each filled cavity's wall of the model into a point; the rest as loaded. */
  private foldFilledWalls() {
    const attribute = this.body?.geometry.getAttribute('position') as THREE.BufferAttribute | undefined;
    if (!attribute) return;
    const positions = attribute.array as Float32Array;
    if (this.bodyPositions) positions.set(this.bodyPositions);
    else if (!this.existing) return;
    this.bodyPositions ??= positions.slice();
    (this.existing ?? []).forEach((run, cavity) => {
      if (!this.filled.has(cavity)) return;
      for (let t = run.start; t < run.start + run.count; t++) {
        for (let c = 3; c < 9; c++) positions[t * 9 + c] = positions[t * 9 + (c % 3)];
      }
    });
    attribute.needsUpdate = true;
    this.requestRender();
  }

  private buildHollow() {
    if (this.hollow) {
      this.model?.remove(this.hollow);
      disposeMesh(this.hollow);
      this.hollow = null;
    }
    const kept = this.hollowData && this.model ? openCavities(this.hollowData, this.filled) : null;
    if (kept && kept.data.triangles > 0 && this.model) {
      this.hollow = meshOf(kept.data, HOLLOW_COLOR, this.clip);
      cutHoles(this.hollow.material as THREE.Material, this.holeUniforms);
      this.runs = kept.runs;
      // Other cavities, other walls: the pooling no longer matches.
      this.pooling = null;
      this.hollow.geometry.setAttribute('color', cavityColors(kept.data.triangles, kept.runs, this.selected));
      this.model.add(this.hollow);
      this.showSections();
    }
    this.setCavitiesVisible(this.xray);
  }

  /** The part of each triangle of the model, from the segmentation preview; null clears it. */
  setSegments(labels: Uint16Array | null) {
    this.segments = labels;
    this.bright = null;
    this.merged = [];
    this.paintSegments();
  }

  /** Brings out some parts of the segmentation (as merged) by dimming the others; null shows all alike. */
  setSegmentHighlight(parts: number[] | null) {
    const next = parts ? new Set(parts) : null;
    const same =
      next === this.bright ||
      (next !== null && this.bright !== null && next.size === this.bright.size && [...next].every((p) => this.bright!.has(p)));
    if (same) return;
    this.bright = next;
    this.paintSegments();
    this.tintSplit();
  }

  /**
   * Turns the parts of the segmentation (as merged) into objects of their own and
   * moves each out from the model's centre by `distance` mm, gliding there when
   * `animate`; at 0 they sit together, still apart as objects. Null makes the model
   * one piece again. The cuts stay open until `setSplitCaps` closes them.
   */
  setSplit(distance: number | null, animate = false) {
    cancelAnimationFrame(this.splitFrame);
    this.splitFrame = 0;
    if (distance === null) {
      this.clearSplit();
      return;
    }
    if (!this.split) this.buildSplit();
    const split = this.split;
    if (!split) return;
    const from = split.distance;
    const still = !animate || from === distance || matchMedia('(prefers-reduced-motion: reduce)').matches;
    // Framed once for the widest spread, so the parts stay in view as they move.
    this.frameSplit(Math.max(from, distance));
    if (still) {
      split.distance = distance;
      this.placeSplit();
      return;
    }
    const start = performance.now();
    const ease = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / SPLIT_MS);
      split.distance = from + (distance - from) * ease(t);
      this.placeSplit();
      this.splitFrame = t < 1 ? requestAnimationFrame(step) : 0;
    };
    this.splitFrame = requestAnimationFrame(step);
  }

  /** Shows one part of the split alone (and frames it); null shows them all. */
  setSplitSolo(part: number | null) {
    if (!this.split || this.split.solo === part) return;
    this.split.solo = part;
    for (const [label, { mesh }] of this.split.parts) mesh.visible = part === null || label === part;
    this.frameSplit();
  }

  /**
   * Caps closing each part's cuts, by part (9 floats per triangle, in the file's
   * coordinates); null removes them. `labels`, when cuts were moved, gives the part
   * of each of the model's triangles as cut (`CUT_THROUGH` for those replaced by
   * pieces, which come with the caps).
   */
  setSplitCaps(caps: Map<number, Float32Array> | null, labels: Uint16Array | null = null) {
    if (!this.split) return;
    const indices = labels ? partIndices(labels, (l) => l) : null;
    for (const [label, part] of this.split.parts) {
      if (indices) part.mesh.geometry.setIndex(new THREE.BufferAttribute(indices.get(label) ?? new Uint32Array(0), 1));
      if (part.cap) {
        part.mesh.remove(part.cap);
        part.cap.geometry.dispose();
        (part.cap.material as THREE.Material).dispose();
        part.cap = null;
      }
      const positions = caps?.get(label);
      if (!positions || positions.length === 0) continue;
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
      part.cap = new THREE.Mesh(geometry, (part.mesh.material as THREE.Material).clone());
      part.cap.frustumCulled = false;
      part.mesh.add(part.cap);
    }
    this.tintSplit();
    this.requestRender();
  }

  /**
   * The pieces of the Cut mode (9 floats per triangle each, in the file's
   * coordinates), split apart by `setSplit` instead of the segment parts; null goes
   * back to the parts.
   */
  setSplitPieces(pieces: Float32Array[] | null) {
    if (pieces === this.pieces) return;
    this.clearSplit();
    this.pieces = pieces;
  }

  private buildSplit() {
    const body = this.body;
    const labels = this.segments;
    const pieces = this.pieces;
    if (!this.model || !body || (!labels && !pieces)) return;
    const position = body.geometry.getAttribute('position') as THREE.BufferAttribute;
    const into = (l: number) => this.merged[l] ?? l;

    // Area-weighted surface centre of each part, in the file's coordinates.
    const centre = new Map<number, [number, number, number, number]>();
    const weigh = (part: number, p: Float32Array, i: number) => {
      const ax = p[i + 3] - p[i], ay = p[i + 4] - p[i + 1], az = p[i + 5] - p[i + 2];
      const bx = p[i + 6] - p[i], by = p[i + 7] - p[i + 1], bz = p[i + 8] - p[i + 2];
      const area = Math.hypot(ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx) / 2;
      const c = centre.get(part) ?? [0, 0, 0, 0];
      for (let a = 0; a < 3; a++) c[a] += (area * (p[i + a] + p[i + 3 + a] + p[i + 6 + a])) / 3;
      c[3] += area;
      centre.set(part, c);
    };
    const geometries = new Map<number, THREE.BufferGeometry>();
    if (pieces) {
      pieces.forEach((positions, part) => {
        for (let i = 0; i < positions.length; i += 9) weigh(part, positions, i);
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
        geometries.set(part, geometry);
      });
    } else if (labels) {
      const p = position.array as Float32Array;
      for (let t = 0; t < labels.length; t++) weigh(into(labels[t]), p, t * 9);
      for (const [part, index] of partIndices(labels, into)) {
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute('position', position);
        geometry.setIndex(new THREE.BufferAttribute(index, 1));
        geometries.set(part, geometry);
      }
    }

    body.updateWorldMatrix(true, false);
    const middle = new THREE.Vector3(0, 0, this.height / 2);
    const group = new THREE.Group();
    const parts = new Map<number, { mesh: THREE.Mesh; direction: THREE.Vector3; cap: THREE.Mesh | null }>();
    let k = 0;
    for (const [part, geometry] of geometries) {
      const material = new THREE.MeshStandardMaterial({
        color: segmentColor(part),
        roughness: 0.7,
        metalness: 0.05,
        flatShading: true,
        side: THREE.DoubleSide,
      });
      const mesh = new THREE.Mesh(geometry, material);
      mesh.matrixAutoUpdate = false;
      // The shared positions span the whole model; bounds per part are not worth computing.
      mesh.frustumCulled = false;
      const c = centre.get(part) ?? [0, 0, 0, 1];
      const world = new THREE.Vector3(c[0] / c[3], c[1] / c[3], c[2] / c[3]).applyMatrix4(body.matrixWorld);
      const direction = world.sub(middle);
      if (direction.lengthSq() < 1e-6) {
        // A part around the centre still needs somewhere to go.
        const a = k * 2.399963;
        direction.set(Math.cos(a), Math.sin(a), 0.3);
      }
      direction.normalize();
      parts.set(part, { mesh, direction, cap: null });
      group.add(mesh);
      k++;
    }
    this.scene.add(group);
    this.model.visible = false;
    // Open parts would confuse the layer preview's section.
    this.clip.constant = OFF;
    this.cap.visible = false;
    this.split = { distance: 0, solo: null, group, parts, radius: this.radius, own: pieces !== null };
    this.tintSplit();
    this.placeCuts();
  }

  private placeSplit() {
    const split = this.split;
    const body = this.body;
    if (!split || !body) return;
    body.updateWorldMatrix(true, false);
    for (const { mesh, direction } of split.parts.values()) {
      const shift = new THREE.Matrix4().makeTranslation(direction.clone().multiplyScalar(split.distance));
      mesh.matrix.multiplyMatrices(shift, body.matrixWorld);
      mesh.matrixWorldNeedsUpdate = true;
    }
    this.requestRender();
  }

  /** Frames the parts spread `spread` mm apart (as now by default), or the one shown alone. */
  private frameSplit(spread = this.split?.distance ?? 0) {
    const split = this.split;
    if (!split) return;
    if (split.solo === null) {
      this.radius = split.radius + spread;
    } else {
      this.radius = Math.max(split.radius * 0.5, 1);
    }
    const target =
      split.solo === null
        ? new THREE.Vector3(0, 0, this.height / 2)
        : new THREE.Vector3(0, 0, this.height / 2).add(
            split.parts.get(split.solo)?.direction.clone().multiplyScalar(spread + split.radius * 0.5) ??
              new THREE.Vector3(),
          );
    const distance = (this.radius / Math.sin(THREE.MathUtils.degToRad(this.camera.fov / 2))) * 1.05;
    this.camera.position.copy(target).addScaledVector(this.viewDir(), distance);
    this.camera.far = Math.max(this.camera.far, distance * 50);
    this.camera.updateProjectionMatrix();
    this.controls.target.copy(target);
    this.controls.update();
    this.requestRender();
  }

  /** Colors of the split parts: dimmed unless brought out, like the joined preview. */
  private tintSplit() {
    if (!this.split) return;
    for (const [label, { mesh, cap }] of this.split.parts) {
      const color = new THREE.Color(segmentColor(label));
      if (this.bright !== null && !this.bright.has(label)) color.lerp(DIMMED, 0.75);
      (mesh.material as THREE.MeshStandardMaterial).color.copy(color);
      if (cap) (cap.material as THREE.MeshStandardMaterial).color.copy(color);
    }
    this.requestRender();
  }

  private clearSplit() {
    const split = this.split;
    if (!split) return;
    this.scene.remove(split.group);
    for (const { mesh, cap } of split.parts.values()) {
      // The positions belong to the model: let go of them first, so disposing
      // frees only this part's index.
      if (!split.own) mesh.geometry.deleteAttribute('position');
      mesh.geometry.dispose();
      (mesh.material as THREE.Material).dispose();
      if (cap) {
        cap.geometry.dispose();
        (cap.material as THREE.Material).dispose();
      }
    }
    this.split = null;
    if (this.model) this.model.visible = true;
    this.radius = split.radius;
    this.setLayer(this.cut);
    this.frame();
    this.placeCuts();
  }

  /**
   * The planes of the Cut mode (in the file's coordinates, radius in mm), each a
   * disc with the section it cuts drawn on the model: loops inside the disc bright,
   * the rest dim. The one `selected` gets arrows to move it, and `onmove` hears
   * where it was moved to once let go. Hidden while pieces are shown apart.
   */
  setCuts(cuts: SceneCut[], selected: number | null, onmove: ((id: number, origin: Triple, normal: Triple) => void) | null) {
    this.cuts = cuts.map((c) => ({ ...c, origin: [...c.origin], normal: [...c.normal] }));
    this.selectedCut = selected;
    this.onCutMove = onmove;
    for (const id of [...this.sections.keys()]) if (!cuts.some((c) => c.id === id)) this.sections.delete(id);
    this.placeCuts();
  }

  /** Whether the arrows of the picked cut move it or turn it. */
  setCutGizmo(mode: 'move' | 'turn') {
    this.cutGizmo.setMode(mode === 'move' ? 'translate' : 'rotate');
    // Turning about its own normal changes nothing.
    this.cutGizmo.showZ = mode === 'move';
    this.requestRender();
  }

  /**
   * Drawing a cut: the left button drags a line across the model (the right one
   * still turns it) and `onknife` gets the plane through the line and the eye,
   * around the loops of its section that lie between the line's ends, or null when
   * none does. Null stops drawing.
   */
  setKnife(onknife: ((cut: KnifeCut | null) => void) | null) {
    this.knife = onknife;
    this.knifeFrom = null;
    this.knifeLine.visible = false;
    this.cutPointer();
  }

  /**
   * Putting the picked cut's pin: a click on the model gives `onplace` the point
   * of the cut's plane under it (file's coordinates); the left button no longer
   * turns the model. Null stops it.
   */
  setPinPlacer(onplace: ((at: Triple) => void) | null) {
    this.placer = onplace;
    this.placeFrom = null;
    this.cutPointer();
  }

  /** The left button draws or places while a cut needs it, and turns the model otherwise. */
  private cutPointer() {
    const busy = this.knife !== null || this.placer !== null;
    this.controls.mouseButtons =
      busy || this.brush
        ? { LEFT: -1 as THREE.MOUSE, MIDDLE: THREE.MOUSE.PAN, RIGHT: THREE.MOUSE.ROTATE }
        : { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.DOLLY, RIGHT: THREE.MOUSE.PAN };
    this.canvas.style.cursor = busy || this.brush || this.drill || this.measure ? 'crosshair' : '';
    this.placeCuts();
  }

  private cutToWorld(cut: SceneCut, model: THREE.Object3D): { origin: THREE.Vector3; normal: THREE.Vector3 } {
    model.updateWorldMatrix(true, false);
    const origin = new THREE.Vector3(...cut.origin).applyMatrix4(model.matrixWorld);
    const normal = new THREE.Vector3(...cut.normal)
      .applyMatrix3(new THREE.Matrix3().getNormalMatrix(model.matrixWorld))
      .normalize();
    return { origin, normal };
  }

  /** A plane on screen (through `origin`, square to `normal`) in the file's coordinates. */
  private planeToLocal(origin: THREE.Vector3, normal: THREE.Vector3, model: THREE.Object3D) {
    model.updateWorldMatrix(true, false);
    // Normals go back through the transpose of the turn and scale.
    const m = new THREE.Matrix3().setFromMatrix4(model.matrixWorld).transpose();
    return { origin: model.worldToLocal(origin.clone()), normal: normal.clone().applyMatrix3(m).normalize() };
  }

  /** Section of the model (and of the hollowing's walls) with a cut's plane, in the file's coordinates. */
  private sectionOf(cut: SceneCut): SectionLoop[] {
    const key = `${cut.origin}|${cut.normal}`;
    const known = this.sections.get(cut.id);
    if (known?.key === key) return known.loops;
    const point = new THREE.Vector3(...cut.origin);
    const normal = new THREE.Vector3(...cut.normal);
    const loops = this.sectionAt(point, normal);
    this.sections.set(cut.id, { key, loops });
    return loops;
  }

  private sectionAt(point: THREE.Vector3, normal: THREE.Vector3): SectionLoop[] {
    const loops: SectionLoop[] = [];
    for (const mesh of [this.body, this.hollow]) {
      const positions = mesh?.geometry.getAttribute('position')?.array as Float32Array | undefined;
      if (positions) loops.push(...sectionLoops(positions, point, normal));
    }
    return loops;
  }

  /** Draws the cuts where the model is now, and puts the arrows on the one picked. */
  private placeCuts() {
    for (const child of [...this.cutGroup.children]) {
      this.cutGroup.remove(child);
      child.traverse((o) => {
        const object = o as THREE.Mesh;
        object.geometry?.dispose();
        (object.material as THREE.Material | undefined)?.dispose?.();
      });
    }
    const model = this.model;
    const shown = model !== null && this.split === null && this.cuts.length > 0;
    let picked: { origin: THREE.Vector3; quaternion: THREE.Quaternion } | null = null;
    if (shown && model) {
      for (const cut of this.cuts) {
        const { origin, normal } = this.cutToWorld(cut, model);
        const quaternion = new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0, 0, 1), normal);
        const selected = cut.id === this.selectedCut;
        const tint = cut.off ? CUT_OFF : CUT_COLOR;
        const disc = new THREE.Mesh(
          new THREE.CircleGeometry(cut.radius, 64),
          new THREE.MeshBasicMaterial({
            color: tint,
            transparent: true,
            opacity: selected ? 0.2 : 0.08,
            side: THREE.DoubleSide,
            depthWrite: false,
          }),
        );
        disc.position.copy(origin);
        disc.quaternion.copy(quaternion);
        disc.renderOrder = 3;
        const rim = new THREE.LineLoop(
          new THREE.BufferGeometry().setFromPoints(
            Array.from({ length: 64 }, (_, i) => {
              const a = (i / 64) * Math.PI * 2;
              return new THREE.Vector3(Math.cos(a) * cut.radius, Math.sin(a) * cut.radius, 0);
            }),
          ),
          new THREE.LineBasicMaterial({ color: tint, transparent: true, opacity: selected ? 0.9 : 0.4 }),
        );
        disc.add(rim);
        this.cutGroup.add(disc);
        if (cut.pin) {
          // Where the pin goes, its width on the plane.
          const at = new THREE.Vector3(...cut.pin.at).applyMatrix4(model.matrixWorld);
          at.sub(normal.clone().multiplyScalar(at.clone().sub(origin).dot(normal)));
          const half = cut.pin.width / 2;
          const mark = new THREE.LineLoop(
            new THREE.BufferGeometry().setFromPoints(
              Array.from({ length: 32 }, (_, i) => {
                const a = (i / 32) * Math.PI * 2;
                return new THREE.Vector3(Math.cos(a) * half, Math.sin(a) * half, 0);
              }),
            ),
            new THREE.LineBasicMaterial({ color: selected ? CUT_SELECTED : tint, depthTest: false, transparent: true }),
          );
          mark.position.copy(at);
          mark.quaternion.copy(quaternion);
          mark.renderOrder = 4;
          this.cutGroup.add(mark);
        }

        // The section: what the disc takes in is cut, the rest is not.
        const inside: number[] = [];
        const outside: number[] = [];
        const p = new THREE.Vector3();
        for (const loop of this.sectionOf(cut)) {
          const points = loop.points;
          const world: THREE.Vector3[] = [];
          for (let i = 0; i < points.length; i += 3) {
            world.push(p.set(points[i], points[i + 1], points[i + 2]).applyMatrix4(model.matrixWorld).clone());
          }
          const within = !cut.off && loop.closed && world.every((w) => w.distanceTo(origin) <= cut.radius);
          const into = within ? inside : outside;
          const last = loop.closed ? world.length : world.length - 1;
          for (let i = 0; i < last; i++) {
            const a = world[i];
            const b = world[(i + 1) % world.length];
            into.push(a.x, a.y, a.z, b.x, b.y, b.z);
          }
        }
        for (const [lines, color, opacity] of [
          [inside, selected ? CUT_SELECTED : CUT_COLOR, 1],
          [outside, 0x8a93a6, 0.5],
        ] as const) {
          if (lines.length === 0) continue;
          const geometry = new THREE.BufferGeometry();
          geometry.setAttribute('position', new THREE.Float32BufferAttribute(lines, 3));
          const segments = new THREE.LineSegments(
            geometry,
            new THREE.LineBasicMaterial({ color, transparent: true, opacity, depthTest: false }),
          );
          segments.renderOrder = 4;
          segments.frustumCulled = false;
          this.cutGroup.add(segments);
        }
        if (selected) {
          // Towards the front: the side a pin goes on when set to it.
          const arrow = new THREE.ArrowHelper(normal, origin, Math.max(cut.radius * 0.6, 2), CUT_SELECTED);
          arrow.renderOrder = 4;
          this.cutGroup.add(arrow);
          picked = { origin, quaternion };
        }
      }
    }
    const gizmo = picked !== null && this.knife === null && this.placer === null && this.onCutMove !== null;
    if (gizmo && picked && !this.cutGizmo.dragging) {
      this.cutHandle.position.copy(picked.origin);
      this.cutHandle.quaternion.copy(picked.quaternion);
    }
    this.cutGizmo.enabled = gizmo;
    this.cutGizmo.getHelper().visible = gizmo;
    if (gizmo && this.cutGizmo.object !== this.cutHandle) this.cutGizmo.attach(this.cutHandle);
    else if (!gizmo && this.cutGizmo.object) this.cutGizmo.detach();
    this.requestRender();
  }

  /** While the arrows move a cut: it follows, its section redrawn once a frame. */
  private cutMoving() {
    const model = this.model;
    const cut = this.cuts.find((c) => c.id === this.selectedCut);
    if (!model || !cut) return;
    const normal = new THREE.Vector3(0, 0, 1).applyQuaternion(this.cutHandle.quaternion);
    const local = this.planeToLocal(this.cutHandle.position, normal, model);
    cut.origin = local.origin.toArray() as Triple;
    cut.normal = local.normal.toArray() as Triple;
    if (!this.cutFrame) {
      this.cutFrame = requestAnimationFrame(() => {
        this.cutFrame = 0;
        this.placeCuts();
      });
    }
  }

  private cutMoved() {
    const cut = this.cuts.find((c) => c.id === this.selectedCut);
    if (cut) this.onCutMove?.(cut.id, [...cut.origin], [...cut.normal]);
  }

  /** Where a pointer event is, in device coordinates. */
  private device(e: PointerEvent): THREE.Vector2 {
    const rect = this.canvas.getBoundingClientRect();
    return new THREE.Vector2(((e.clientX - rect.left) / rect.width) * 2 - 1, -((e.clientY - rect.top) / rect.height) * 2 + 1);
  }

  private knifeDown = (e: PointerEvent) => {
    if (!this.knife || e.button !== 0) return;
    this.knifeFrom = this.device(e);
    try {
      this.canvas.setPointerCapture(e.pointerId);
    } catch {
      // Not a live pointer (e.g. synthetic); drawing works without capture.
    }
  };

  private knifeMove = (e: PointerEvent) => {
    const from = this.knifeFrom;
    if (!this.knife || !from) return;
    // Just past the near plane, so it is drawn over everything.
    const a = new THREE.Vector3(from.x, from.y, -0.9).unproject(this.camera);
    const to = this.device(e);
    const b = new THREE.Vector3(to.x, to.y, -0.9).unproject(this.camera);
    this.knifeLine.geometry.setFromPoints([a, b]);
    this.knifeLine.visible = true;
    this.requestRender();
  };

  private knifeUp = (e: PointerEvent) => {
    const from = this.knifeFrom;
    if (!this.knife || !from || e.button !== 0) return;
    this.knifeFrom = null;
    this.knifeLine.visible = false;
    this.requestRender();
    const to = this.device(e);
    const rect = this.canvas.getBoundingClientRect();
    // A click, not a line.
    if (Math.hypot(((to.x - from.x) * rect.width) / 2, ((to.y - from.y) * rect.height) / 2) < 8) return;
    this.knife(this.knifeCut(from, to));
  };

  private placeDown = (e: PointerEvent) => {
    if (this.placer && e.button === 0) this.placeFrom = new THREE.Vector2(e.clientX, e.clientY);
  };

  private placeUp = (e: PointerEvent) => {
    const from = this.placeFrom;
    this.placeFrom = null;
    const model = this.model;
    const cut = this.cuts.find((c) => c.id === this.selectedCut);
    if (!this.placer || !from || e.button !== 0 || !model || !cut) return;
    // A click, not a drag.
    if (Math.hypot(e.clientX - from.x, e.clientY - from.y) >= 8) return;
    const { origin, normal } = this.cutToWorld(cut, model);
    const ray = new THREE.Raycaster();
    ray.setFromCamera(this.device(e), this.camera);
    const hit = ray.ray.intersectPlane(new THREE.Plane().setFromNormalAndCoplanarPoint(normal, origin), new THREE.Vector3());
    if (!hit || hit.distanceTo(origin) > cut.radius) return;
    this.placer(model.worldToLocal(hit).toArray() as Triple);
  };

  /** The cut a line on screen from `a` to `b` draws (device coordinates), if it crosses a part. */
  private knifeCut(a: THREE.Vector2, b: THREE.Vector2): KnifeCut | null {
    const model = this.model;
    if (!model) return null;
    this.camera.updateMatrixWorld();
    const eye = this.camera.position.clone();
    const pa = new THREE.Vector3(a.x, a.y, 0.5).unproject(this.camera).sub(eye);
    const pb = new THREE.Vector3(b.x, b.y, 0.5).unproject(this.camera).sub(eye);
    const normal = pa.cross(pb).normalize();
    if (normal.lengthSq() < 0.5) return null;
    const local = this.planeToLocal(eye, normal, model);
    model.updateWorldMatrix(true, false);
    const line = b.clone().sub(a);
    const span = line.lengthSq();
    const kept: THREE.Vector3[] = [];
    const p = new THREE.Vector3();
    for (const loop of this.sectionAt(local.origin, local.normal)) {
      if (!loop.closed) continue;
      const world: THREE.Vector3[] = [];
      let within = true;
      for (let i = 0; i < loop.points.length && within; i += 3) {
        const w = p.set(loop.points[i], loop.points[i + 1], loop.points[i + 2]).applyMatrix4(model.matrixWorld).clone();
        const screen = w.clone().project(this.camera);
        const t = ((screen.x - a.x) * line.x + (screen.y - a.y) * line.y) / span;
        within = t >= -0.01 && t <= 1.01 && screen.z < 1;
        world.push(w);
      }
      if (within) kept.push(...world);
    }
    if (kept.length === 0) return null;
    const centre = kept.reduce((sum, w) => sum.add(w), new THREE.Vector3()).divideScalar(kept.length);
    const reach = Math.max(...kept.map((w) => w.distanceTo(centre)));
    const origin = model.worldToLocal(centre.clone());
    return {
      origin: origin.toArray() as Triple,
      normal: local.normal.toArray() as Triple,
      radius: Math.round((reach * 1.08 + 0.5) * 10) / 10,
    };
  }

  /**
   * The model check of the Repair action: the shell and flags (non-zero: degenerate,
   * duplicated or flipped) of each triangle and the open and non-manifold edges, 6 floats each. Null clears it.
   */
  setRepair(report: { shells: Uint16Array; flags: Uint8Array; open: Float32Array; nonManifold: Float32Array } | null) {
    if (this.repair) {
      this.model?.remove(this.repair.lines);
      for (const line of this.repair.lines.children as THREE.LineSegments[]) {
        line.geometry.dispose();
        (line.material as THREE.Material).dispose();
      }
      this.repair = null;
    }
    this.repairShell = null;
    if (report && this.body && this.model) {
      const lines = new THREE.Group();
      for (const [positions, color] of [
        [report.open, OPEN_EDGE],
        [report.nonManifold, NON_MANIFOLD_EDGE],
      ] as const) {
        if (positions.length === 0) continue;
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
        // Drawn over the model, so edges hidden behind it are found too.
        const line = new THREE.LineSegments(
          geometry,
          new THREE.LineBasicMaterial({ color, depthTest: false, clippingPlanes: [this.clip] }),
        );
        line.renderOrder = 2;
        lines.add(line);
      }
      lines.visible = this.showRepair;
      this.model.add(lines);
      this.repair = { shells: report.shells, flags: report.flags, lines };
    }
    this.paintRepair();
  }

  /** The model as repaired for the view (`repair-fix/...`); null drops it. */
  setRepaired(data: MeshData | null) {
    if (this.repaired) {
      this.model?.remove(this.repaired);
      disposeMesh(this.repaired);
      this.repaired = null;
    }
    if (data && this.model && this.body) {
      const material = this.body.material as THREE.MeshStandardMaterial;
      this.repaired = meshOf(data, material.userData.color ?? material.color.getHex(), this.clip);
      this.model.add(this.repaired);
    }
    this.paintRepair();
  }

  /** Shows the repaired model in place of the file's, while the Repair action shows. */
  setRepairedVisible(visible: boolean) {
    this.showRepaired = visible;
    this.repairShell = null;
    this.paintRepair();
  }

  /** Shows the check of the Repair action: problems in red, shells apart from the first in their color. */
  setRepairVisible(visible: boolean) {
    this.showRepair = visible;
    this.repairShell = null;
    this.paintRepair();
  }

  /** Brings out one shell of the check, the rest see-through and a box around it; null shows all. */
  setRepairHighlight(shell: number | null) {
    if (shell === this.repairShell) return;
    this.repairShell = shell;
    this.paintRepair();
  }

  private paintRepair() {
    const body = this.body;
    if (this.repairBox) {
      this.model?.remove(this.repairBox);
      this.repairBox.dispose();
      this.repairBox = null;
    }
    const fixed = this.showRepair && this.showRepaired && this.repaired !== null;
    if (this.repair) this.repair.lines.visible = this.showRepair && !fixed;
    if (this.repaired) this.repaired.visible = fixed;
    if (!body) return;
    body.visible = !fixed;
    const material = body.material as THREE.MeshStandardMaterial;
    const repair = this.repair;
    const triangles = body.geometry.getAttribute('position').count / 3;
    const on = this.showRepair && repair !== null && repair.shells.length === triangles;
    if (on) {
      const shown = this.repairShell;
      const colors = new Float32Array(triangles * 12);
      const palette = new Map<number, THREE.Color>();
      const base = new THREE.Color(material.userData.color ?? material.color.getHex());
      const box = new THREE.Box3();
      const positions = body.geometry.getAttribute('position');
      const corner = new THREE.Vector3();
      for (let t = 0; t < triangles; t++) {
        const shell = repair.shells[t];
        let color: THREE.Color;
        if (repair.flags[t] !== 0) {
          color = PROBLEM;
        } else {
          color = palette.get(shell) ?? (shell === 0 ? base : new THREE.Color(segmentColor(shell)));
          palette.set(shell, color);
        }
        const alpha = shown === null || shell === shown ? 1 : 0.08;
        if (shown !== null && shell === shown) {
          for (let v = 0; v < 3; v++) box.expandByPoint(corner.fromBufferAttribute(positions, t * 3 + v));
        }
        for (let v = 0; v < 3; v++) colors.set([color.r, color.g, color.b, alpha], t * 12 + v * 4);
      }
      body.geometry.setAttribute('color', new THREE.BufferAttribute(colors, 4));
      material.userData.color ??= material.color.getHex();
      material.color.set(0xffffff);
      material.vertexColors = true;
      material.transparent = shown !== null;
      material.depthWrite = shown === null;
      this.repairPainted = true;
      if (shown !== null && !fixed && !box.isEmpty() && this.model) {
        // Tiny shells get a box big enough to find.
        const least = this.radius * 0.05;
        const size = box.getSize(new THREE.Vector3()).max(new THREE.Vector3(least, least, least));
        box.setFromCenterAndSize(box.getCenter(new THREE.Vector3()), size);
        this.repairBox = new THREE.Box3Helper(box, PROBLEM_BOX);
        (this.repairBox.material as THREE.LineBasicMaterial).depthTest = false;
        this.repairBox.renderOrder = 3;
        this.model.add(this.repairBox);
      }
    } else if (this.repairPainted) {
      body.geometry.deleteAttribute('color');
      material.color.set(material.userData.color ?? 0x8fa1bd);
      material.vertexColors = false;
      material.transparent = false;
      material.depthWrite = true;
      this.repairPainted = false;
      // Whatever the Segment action wants painted comes back.
      this.paintSegments();
    }
    material.needsUpdate = true;
    this.requestRender();
  }

  /** Paints merged parts as one: `into[p]` is the part that part `p` was merged into. */
  setSegmentMerges(into: number[]) {
    this.merged = into;
    this.paintSegments();
  }

  /** Paints each part of the segmentation in its color (`segmentColor`), or the model in its own. */
  setSegmentsVisible(visible: boolean) {
    this.showSegments = visible;
    // The list that pointed at parts is gone with the panel.
    this.bright = null;
    this.paintSegments();
  }

  private paintSegments() {
    const body = this.body;
    // The Repair, Orient and Thickness actions paint the body while they show; segments wait.
    if (!body || this.repairPainted || this.orientPainted || this.thicknessPainted) return;
    const material = body.material as THREE.MeshStandardMaterial;
    const labels = this.segments;
    const triangles = body.geometry.getAttribute('position').count / 3;
    const on = this.showSegments && labels !== null && labels.length === triangles;
    if (on) {
      // Repainted on every hover: reuse the buffer rather than allocate one per move.
      const current = body.geometry.getAttribute('color') as THREE.BufferAttribute | undefined;
      const attribute =
        current && current.count === triangles * 3
          ? current
          : new THREE.BufferAttribute(new Float32Array(triangles * 9), 3);
      this.fillColors(attribute.array as Float32Array, labels, 0, triangles - 1);
      if (attribute === current) attribute.needsUpdate = true;
      else body.geometry.setAttribute('color', attribute);
      material.userData.color ??= material.color.getHex();
      material.color.set(0xffffff);
    } else if (material.vertexColors) {
      body.geometry.deleteAttribute('color');
      material.color.set(material.userData.color ?? 0x8fa1bd);
    }
    material.vertexColors = on;
    material.needsUpdate = true;
    this.requestRender();
  }

  /** Writes the color of triangles `first` to `last` (as merged and brought out) into `colors`. */
  private fillColors(colors: Float32Array, labels: Uint16Array, first: number, last: number) {
    const palette = new Map<number, THREE.Color>();
    for (let t = first; t <= last; t++) {
      const label = labels[t];
      let color = palette.get(label);
      if (!color) {
        const shown = this.merged[label] ?? label;
        color = new THREE.Color(segmentColor(shown));
        if (this.bright !== null && !this.bright.has(shown)) color.lerp(DIMMED, 0.75);
        palette.set(label, color);
      }
      for (let v = 0; v < 3; v++) {
        colors[t * 9 + v * 3] = color.r;
        colors[t * 9 + v * 3 + 1] = color.g;
        colors[t * 9 + v * 3 + 2] = color.b;
      }
    }
  }

  /**
   * Updates the colors of the painted triangles, uploading only the runs around
   * them: the triangles under a brush can lie far apart in the file's order.
   */
  private recolor(changed: number[]) {
    const attribute = this.body?.geometry.getAttribute('color') as THREE.BufferAttribute | undefined;
    if (!attribute || !this.segments || !this.showSegments) return;
    changed.sort((a, b) => a - b);
    attribute.clearUpdateRanges();
    let first = changed[0];
    let last = first;
    const flush = () => {
      this.fillColors(attribute.array as Float32Array, this.segments!, first, last);
      attribute.addUpdateRange(first * 9, (last - first + 1) * 9);
    };
    for (const t of changed) {
      // Nearby runs go up together; a few untouched triangles cost less than another upload.
      if (t - last > 64) {
        flush();
        first = t;
      }
      last = t;
    }
    flush();
    attribute.needsUpdate = true;
  }

  /**
   * Shows the cavities of the hollowing: the model turns see-through and each
   * cavity takes its color (`cavityColor`).
   */
  setCavitiesVisible(visible: boolean) {
    this.xray = visible;
    for (const mesh of this.model?.children ?? []) {
      // Groups of holes and marks keep their own look.
      if (!(mesh instanceof THREE.Mesh)) continue;
      const material = mesh.material as THREE.MeshStandardMaterial;
      if (mesh === this.hollow) {
        material.vertexColors = visible;
        material.color.set(visible ? 0xffffff : HOLLOW_COLOR);
      } else {
        material.transparent = visible;
        // Fainter still while pools are painted, so they stand out.
        material.opacity = visible ? (this.pooling ? 0.08 : 0.18) : 1;
        material.depthWrite = !visible;
      }
      material.needsUpdate = true;
    }
    this.requestRender();
  }

  setSupportsVisible(visible: boolean) {
    this.showSupports = visible;
    for (const mesh of this.supports) mesh.visible = visible;
    this.requestRender();
  }

  /** Points the camera at the whole model from the default angle (or along the axis it looks along). */
  frame() {
    const distance = (this.radius / Math.sin(THREE.MathUtils.degToRad(this.camera.fov / 2))) * 1.05;
    const target = new THREE.Vector3(0, 0, this.height / 2);
    this.camera.position.copy(target).addScaledVector(this.viewDir(), distance);
    this.camera.near = distance / 200;
    this.camera.far = distance * 50;
    this.camera.updateProjectionMatrix();
    this.controls.target.copy(target);
    this.controls.minDistance = distance * 0.015;
    this.controls.maxDistance = distance * 10;
    this.controls.update();
    this.requestRender();
  }

  dispose() {
    cancelAnimationFrame(this.frameRequest);
    cancelAnimationFrame(this.brushFrame);
    cancelAnimationFrame(this.splitFrame);
    this.resize.disconnect();
    this.controls.dispose();
    this.canvas.removeEventListener('pointermove', this.brushMove);
    this.canvas.removeEventListener('pointerdown', this.brushDown);
    this.canvas.removeEventListener('pointerup', this.brushUp);
    this.canvas.removeEventListener('pointerleave', this.brushLeave);
    this.canvas.removeEventListener('pointermove', this.drillMove);
    this.canvas.removeEventListener('pointerdown', this.drillDown);
    this.canvas.removeEventListener('pointerup', this.drillUp);
    this.canvas.removeEventListener('pointerleave', this.drillLeave);
    this.canvas.removeEventListener('pointerdown', this.orientDown);
    this.canvas.removeEventListener('pointerup', this.orientUp);
    this.canvas.removeEventListener('pointerdown', this.knifeDown);
    this.canvas.removeEventListener('pointermove', this.knifeMove);
    this.canvas.removeEventListener('pointerup', this.knifeUp);
    this.canvas.removeEventListener('pointerdown', this.placeDown);
    this.canvas.removeEventListener('pointerup', this.placeUp);
    cancelAnimationFrame(this.cutFrame);
    this.gizmo.dispose();
    this.cutGizmo.dispose();
    this.circleGizmo.dispose();
    this.clearModel();
    this.knifeLine.geometry.dispose();
    (this.knifeLine.material as THREE.Material).dispose();
    for (const mesh of [this.cap, this.ring]) {
      mesh.geometry.dispose();
      (mesh.material as THREE.Material).dispose();
    }
    this.pick.target.dispose();
    this.pick.material.dispose();
    this.renderer.dispose();
  }

  /**
   * Paint brush over the segmentation: the left button paints the triangles within
   * `radius` mm into `part` (the right button turns the model meanwhile, the middle
   * one pans); `onstroke` is called when a stroke ends. Null puts the pointer back.
   */
  setBrush(brush: { radius: number; part: number; onstroke: () => void } | null) {
    this.brush = brush;
    this.controls.mouseButtons =
      brush || this.knife || this.placer
        ? { LEFT: -1 as THREE.MOUSE, MIDDLE: THREE.MOUSE.PAN, RIGHT: THREE.MOUSE.ROTATE }
      : { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.DOLLY, RIGHT: THREE.MOUSE.PAN };
    this.canvas.style.cursor = brush || this.drill || this.measure || this.knife || this.placer ? 'crosshair' : '';
    if (!brush) {
      this.stroking = false;
      this.ring.visible = false;
      this.requestRender();
    } else if (this.brushAt) {
      this.brushStep();
    }
  }

  /** The borders between the segment parts as painted now (each part through `merges`), as cuts. */
  segmentBorderCuts(merges: number[]): { cuts: BorderCut[]; bent: number } | null {
    const positions = this.body?.geometry.getAttribute('position')?.array as Float32Array | undefined;
    if (!positions || !this.segments) return null;
    return borderCuts(positions, Array.from(this.segments, (l) => merges[l] ?? l));
  }

  /** The part of each triangle as painted so far (the labels given to `setSegments`, changed in place). */
  get segmentLabels(): Uint16Array | null {
    return this.segments;
  }

  private brushMove = (e: PointerEvent) => {
    if (!this.brush) return;
    this.brushAt = { x: e.clientX, y: e.clientY };
    // At most one look-up per frame, however fast the pointer moves.
    if (!this.brushFrame) {
      this.brushFrame = requestAnimationFrame(() => {
        this.brushFrame = 0;
        this.brushStep();
      });
    }
  };

  private brushDown = (e: PointerEvent) => {
    if (!this.brush || e.button !== 0) return;
    this.stroking = true;
    this.brushAt = { x: e.clientX, y: e.clientY };
    try {
      // Keeps the stroke going when the pointer leaves the canvas.
      this.canvas.setPointerCapture(e.pointerId);
    } catch {
      // Not a live pointer (e.g. synthetic); painting works without capture.
    }
    this.brushStep();
  };

  private brushUp = (e: PointerEvent) => {
    if (e.button !== 0 || !this.stroking) return;
    this.stroking = false;
    this.brush?.onstroke();
  };

  private brushLeave = () => {
    if (this.stroking) return;
    this.brushAt = null;
    this.ring.visible = false;
    this.requestRender();
  };

  private brushStep() {
    const brush = this.brush;
    const at = this.brushAt;
    const point = brush && at ? this.surfaceAt(at.x, at.y) : null;
    if (!brush || !point) {
      this.ring.visible = false;
      this.requestRender();
      return;
    }
    // Facing the camera, the size of the brush in mm.
    this.ring.position.copy(point);
    this.ring.quaternion.copy(this.camera.quaternion);
    this.ring.scale.setScalar(brush.radius);
    this.ring.visible = true;
    if (this.stroking) this.paintAt(point, brush.radius, brush.part);
    this.requestRender();
  }

  /** The point of the model under the pointer, from one pixel of depth; null over empty space. */
  private surfaceAt(x: number, y: number): THREE.Vector3 | null {
    if (!this.model) return null;
    const rect = this.canvas.getBoundingClientRect();
    const [px, py] = [x - rect.left, y - rect.top];
    if (px < 0 || py < 0 || px >= rect.width || py >= rect.height) return null;

    const hidden = [this.cap, this.ring, this.bed, this.holes, this.measureMarks, this.circleGizmo.getHelper()].filter(
      (o) => o?.visible,
    ) as THREE.Object3D[];
    for (const o of hidden) o.visible = false;
    const clear = this.renderer.getClearColor(new THREE.Color());
    const alpha = this.renderer.getClearAlpha();
    this.camera.setViewOffset(rect.width, rect.height, px, py, 1, 1);
    this.scene.overrideMaterial = this.pick.material;
    this.renderer.setRenderTarget(this.pick.target);
    this.renderer.setClearColor(0xffffff, 1);
    this.renderer.clear();
    this.renderer.render(this.scene, this.camera);
    this.renderer.readRenderTargetPixels(this.pick.target, 0, 0, 1, 1, this.pick.pixel);
    this.renderer.setRenderTarget(null);
    this.renderer.setClearColor(clear, alpha);
    this.scene.overrideMaterial = null;
    this.camera.clearViewOffset();
    for (const o of hidden) o.visible = true;

    // Unpack three's RGBA depth packing (`unpackRGBAToDepth`).
    const [r, g, b, a] = this.pick.pixel;
    if (r === 255 && g === 255 && b === 255 && a === 255) return null;
    const down = 255 / 256;
    const depth = (r / 255) * down + (g / 255) * (down / 256) + (b / 255) * (down / 65536) + (a / 255) / 16777216;
    const ndc = new THREE.Vector3((px / rect.width) * 2 - 1, -(py / rect.height) * 2 + 1, depth * 2 - 1);
    return ndc.unproject(this.camera);
  }

  /**
   * Starts drilling holes: a click on the model (not a drag, which still turns it)
   * drills one `diameter` mm wide straight in from the surface and calls `onhole`
   * with it; the ring shows where. Null stops.
   */
  setDrill(drill: { diameter: number; depth: number; onhole: (hole: Hole) => void } | null) {
    this.drill = drill;
    this.canvas.style.cursor = drill || this.brush || this.measure || this.knife ? 'crosshair' : '';
    if (!drill) {
      this.ring.visible = false;
      this.requestRender();
    } else if (this.drillAt) {
      this.drillStep();
    }
  }

  /**
   * Shows the holes drilled, in the model's coordinates; `bright` stands out. Cut,
   * they go through the model and the cavity walls, lined with their own wall;
   * otherwise they are marked as dark pegs.
   */
  setHoles(holes: Hole[], bright: number | null = null, cut = this.holesCut) {
    this.holesCut = cut;
    if (this.holes) {
      this.holes.parent?.remove(this.holes);
      for (const mesh of this.holes.children as THREE.Mesh[]) {
        mesh.geometry.dispose();
        (mesh.material as THREE.Material).dispose();
      }
      this.holes = null;
    }
    const cuts = cut ? holes.slice(0, MAX_CUT_HOLES) : [];
    const uniforms = this.holeUniforms;
    uniforms.holeCount.value = cuts.length;
    cuts.forEach((hole, i) => {
      uniforms.holeAt.value[i].fromArray(hole.at);
      uniforms.holeDir.value[i].fromArray(hole.dir);
      uniforms.holeSize.value[i].set(hole.diameter / 2, hole.length, HOLE_LIP);
    });
    if (holes.length > 0 && this.model) {
      this.holes = new THREE.Group();
      const up = new THREE.Vector3(0, 1, 0);
      const wall = (this.body?.material as THREE.MeshStandardMaterial | undefined)?.userData.color ?? 0x8fa1bd;
      holes.forEach((hole, i) => {
        const dir = new THREE.Vector3(...hole.dir);
        const lined = i < cuts.length;
        // Marked: from just outside the surface. Cut: the lining, from the surface in.
        const from = new THREE.Vector3(...hole.at).addScaledVector(dir, lined ? 0 : -HOLE_LIP);
        const length = hole.length + (lined ? 0 : HOLE_LIP);
        const mesh = new THREE.Mesh(
          new THREE.CylinderGeometry(hole.diameter / 2, hole.diameter / 2, length, 32, 1, lined),
          new THREE.MeshStandardMaterial({
            color: i === bright ? HOLE_BRIGHT : lined ? wall : hole.cavity === null ? HOLE_BLIND : HOLE_COLOR,
            roughness: 0.9,
            // Seen from outside, a hole shows the inside of its lining.
            side: lined ? THREE.BackSide : THREE.FrontSide,
            flatShading: lined,
            clippingPlanes: [this.clip],
          }),
        );
        mesh.position.copy(from).addScaledVector(dir, length / 2);
        mesh.quaternion.setFromUnitVectors(up, dir);
        this.holes!.add(mesh);
      });
      this.model.add(this.holes);
    }
    this.requestRender();
  }

  private drillMove = (e: PointerEvent) => {
    // Measuring, a click does not drill: no ring.
    if (!this.drill || this.measure) return;
    this.drillAt = { x: e.clientX, y: e.clientY };
    if (!this.drillFrame) {
      this.drillFrame = requestAnimationFrame(() => {
        this.drillFrame = 0;
        this.drillStep();
      });
    }
  };

  /**
   * The Orient action's sphere: each point of it colored by how printing goes with
   * that side of the model facing the plate (green best, red worst). It turns with
   * the model. Null takes it away.
   */
  setOrientSphere(survey: Survey | null) {
    if (this.orientSphere) {
      this.scene.remove(this.orientSphere);
      this.orientSphere.geometry.dispose();
      (this.orientSphere.material as THREE.Material).dispose();
      this.orientSphere = null;
    }
    if (survey && survey.scores.length > 0) {
      const geometry = new THREE.IcosahedronGeometry(1, 5);
      const positions = geometry.getAttribute('position');
      const colors = new Float32Array(positions.count * 3);
      const v = new THREE.Vector3();
      const color = new THREE.Color();
      const d = survey.downs;
      // Colored by rank, so the best tenth is as green and the worst as red whatever
      // the spread of the scores.
      const order = [...survey.scores.keys()].sort((a, b) => survey.scores[a] - survey.scores[b]);
      const rank = new Float32Array(order.length);
      order.forEach((k, i) => (rank[k] = i / Math.max(1, order.length - 1)));
      for (let i = 0; i < positions.count; i++) {
        v.fromBufferAttribute(positions, i).normalize();
        // The nearest directions surveyed, weighted by how near.
        let sum = 0;
        let weight = 0;
        for (let k = 0; k < survey.scores.length; k++) {
          const near = v.x * d[k * 3] + v.y * d[k * 3 + 1] + v.z * d[k * 3 + 2];
          if (near < 0.97) continue;
          const w = 1 / (1.0001 - near);
          sum += w * rank[k];
          weight += w;
        }
        rampColor(color, weight > 0 ? sum / weight : 0.5);
        colors.set([color.r, color.g, color.b], i * 3);
      }
      geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3));
      this.orientSphere = new THREE.Mesh(
        geometry,
        new THREE.MeshBasicMaterial({
          vertexColors: true,
          transparent: true,
          opacity: 0.6,
          depthWrite: false,
          // Only its far half, behind the model: clicks land on the color seen.
          side: THREE.BackSide,
        }),
      );
      this.orientSphere.renderOrder = 1;
      this.scene.add(this.orientSphere);
      this.placeOrientSphere(this.height);
    }
    this.requestRender();
  }

  /** Around the model's middle, turned as it is, a little larger than it. */
  private placeOrientSphere(height: number) {
    const sphere = this.orientSphere;
    if (!sphere) return;
    sphere.position.set(0, 0, height / 2);
    sphere.quaternion.copy(this.rotation);
    sphere.scale.setScalar(this.radius * 1.1);
  }

  /** Calls `pick` with the side of the model clicked on the sphere; null stops. */
  setOrientPick(pick: ((down: [number, number, number]) => void) | null) {
    this.orientPick = pick;
  }

  /** The side of the scaled model facing the plate now, as `setOrientSphere`'s directions are. */
  get facingDown(): [number, number, number] {
    const down = new THREE.Vector3(0, 0, -1).applyQuaternion(this.rotation.clone().invert());
    return down.toArray() as [number, number, number];
  }

  private orientDown = (e: PointerEvent) => {
    if (this.orientPick && !this.measure && e.button === 0 && !this.gizmo.axis) this.orientDownAt = { x: e.clientX, y: e.clientY };
  };

  private orientUp = (e: PointerEvent) => {
    const down = this.orientDownAt;
    this.orientDownAt = null;
    const sphere = this.orientSphere;
    // A drag turns the view; only a click picks.
    if (!this.orientPick || !sphere || !down || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return;
    const rect = this.canvas.getBoundingClientRect();
    const pointer = new THREE.Vector2(
      ((e.clientX - rect.left) / rect.width) * 2 - 1,
      -((e.clientY - rect.top) / rect.height) * 2 + 1,
    );
    const caster = new THREE.Raycaster();
    caster.setFromCamera(pointer, this.camera);
    const hit = caster.intersectObject(sphere, false)[0];
    if (!hit) return;
    const side = sphere.worldToLocal(hit.point.clone()).normalize();
    this.orientPick(side.toArray() as [number, number, number]);
  };

  /**
   * Paints the Orient action's map on the model, a byte per triangle as
   * `orient-map/...` gives it: how much it needs supports (0 to 200, green to red),
   * `ORIENT_ISLAND` by an island, `ORIENT_CUP` inside a suction cup. Null clears it.
   */
  setOrientMap(marks: Uint8Array | null) {
    const body = this.body;
    if (!body) return;
    const material = body.material as THREE.MeshStandardMaterial;
    const triangles = body.geometry.getAttribute('position').count / 3;
    if (marks && marks.length === triangles) {
      const colors = new Float32Array(triangles * 9);
      const color = new THREE.Color();
      for (let t = 0; t < triangles; t++) {
        const m = marks[t];
        if (m === ORIENT_ISLAND) color.copy(ISLAND_COLOR);
        else if (m === ORIENT_CUP) color.copy(CUP_COLOR);
        else rampColor(color, m / 200);
        for (let v = 0; v < 3; v++) colors.set([color.r, color.g, color.b], t * 9 + v * 3);
      }
      body.geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3));
      material.userData.color ??= material.color.getHex();
      material.color.set(0xffffff);
      material.vertexColors = true;
      this.orientPainted = true;
    } else if (this.orientPainted) {
      this.orientPainted = false;
      // Whatever the other actions want painted comes back.
      this.unpaint();
    }
    material.needsUpdate = true;
    this.requestRender();
  }

  /**
   * The wall under each triangle (`thickness/...`, in mm, NaN where unknown), painted
   * on the model while `min` is given: red under `min`, orange to green up to three
   * times it. Kept for the measure even while not painted; null forgets it.
   */
  setThicknessMap(walls: Float32Array | null, min: number | null) {
    const body = this.body;
    if (!body) return;
    const material = body.material as THREE.MeshStandardMaterial;
    const triangles = body.geometry.getAttribute('position').count / 3;
    this.walls = walls && walls.length === triangles ? walls : null;
    if (this.walls && min !== null) {
      const colors = new Float32Array(triangles * 9);
      const color = new THREE.Color();
      for (let t = 0; t < triangles; t++) {
        const w = this.walls[t];
        if (Number.isNaN(w)) color.copy(DIMMED);
        else if (w < min) color.copy(THIN_COLOR);
        else rampColor(color, 0.75 * (1 - Math.min(1, (w - min) / (2 * min))));
        for (let v = 0; v < 3; v++) colors.set([color.r, color.g, color.b], t * 9 + v * 3);
      }
      body.geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3));
      material.userData.color ??= material.color.getHex();
      material.color.set(0xffffff);
      material.vertexColors = true;
      this.thicknessPainted = true;
    } else if (this.thicknessPainted) {
      this.thicknessPainted = false;
      this.unpaint();
    }
    material.needsUpdate = true;
    // The walls at the points measured may be known now.
    if (this.measure) this.placeMeasure();
    this.requestRender();
  }

  /** Takes a map off the model unless another one is painted on it, then segments come back. */
  private unpaint() {
    const body = this.body;
    if (!body || this.orientPainted || this.thicknessPainted || this.repairPainted) return;
    const material = body.material as THREE.MeshStandardMaterial;
    body.geometry.deleteAttribute('color');
    material.color.set(material.userData.color ?? 0x8fa1bd);
    material.vertexColors = false;
    material.needsUpdate = true;
    this.paintSegments();
  }

  /** The wall around a point of the model (its coordinates), from the thickness map, if known. */
  private wallAt(local: THREE.Vector3): number | null {
    const body = this.body;
    const walls = this.walls;
    if (!body || !walls) return null;
    const positions = body.geometry.getAttribute('position').array as Float32Array;
    this.triangleGrid ??= new TriangleGrid(positions);
    const near: number[] = [];
    for (const radius of [0.3, 1.5]) {
      this.triangleGrid.near(local.toArray() as [number, number, number], radius, this.scale.toArray() as [number, number, number], (t) => {
        if (!Number.isNaN(walls[t])) near.push(walls[t]);
      });
      if (near.length > 0) break;
    }
    if (near.length === 0) return null;
    near.sort((a, b) => a - b);
    return near[Math.floor(near.length / 2)];
  }

  /**
   * Measuring: a click on the model (not a drag) puts a point on its surface, a
   * second one shows the distance between them, a third starts again. `onchange`
   * hears the points (in mm, on the bed's axes), the distance and the wall at each
   * point when the thickness map is known. Null stops and takes the points away.
   */
  setMeasure(onchange: ((measure: Measure | null) => void) | null) {
    const was = this.measure;
    this.measure = onchange ? { points: was?.points ?? [], onchange } : null;
    this.canvas.style.cursor = onchange || this.drill || this.brush || this.knife ? 'crosshair' : '';
    if (!onchange) was?.onchange(null);
    if (onchange) this.drillLeave();
    this.placeMeasure();
  }

  /** Forgets the points measured (or the circle), staying in measuring. */
  clearMeasure() {
    if (!this.measure) return;
    if (this.circleMode) this.circle = null;
    else this.measure.points = [];
    this.placeMeasure();
  }

  /**
   * The ruler measures with a circle: a click puts it flat at the height of the
   * point clicked (on the bed over empty space), and arrows move it.
   */
  setMeasureCircle(on: boolean) {
    this.circleMode = on;
    this.placeMeasure();
  }

  /** The radius of the ruler's circle, mm. */
  setMeasureRadius(radius: number) {
    this.circleRadius = radius;
    this.placeMeasure();
  }

  private measureDown = (e: PointerEvent) => {
    if (this.measure && e.button === 0 && !this.gizmo.axis && !this.circleGizmo.axis)
      this.measureDownAt = { x: e.clientX, y: e.clientY };
  };

  private measureUp = (e: PointerEvent) => {
    const down = this.measureDownAt;
    this.measureDownAt = null;
    const measure = this.measure;
    // A drag turns the view; only a click measures.
    if (!measure || !this.model || !down || e.button !== 0 || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return;
    if (this.circleMode) {
      // On the model where it was clicked, or on the bed.
      let centre = this.surfaceAt(e.clientX, e.clientY);
      if (!centre) {
        const ray = new THREE.Raycaster();
        ray.setFromCamera(this.device(e), this.camera);
        centre = ray.ray.intersectPlane(new THREE.Plane(new THREE.Vector3(0, 0, 1), 0), new THREE.Vector3());
      }
      if (!centre) return;
      this.circle = centre;
      this.placeMeasure();
      return;
    }
    const point = this.surfaceAt(e.clientX, e.clientY);
    if (!point) return;
    this.model.updateWorldMatrix(true, false);
    if (measure.points.length >= 2) measure.points = [];
    measure.points.push(this.model.worldToLocal(point));
    this.placeMeasure();
  };

  /** Puts the marks of the measure where its points are now, and tells how far apart. */
  private placeMeasure() {
    if (this.measureMarks) {
      this.scene.remove(this.measureMarks);
      this.measureMarks.traverse((o) => {
        if (o instanceof THREE.Mesh || o instanceof THREE.Line) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
      this.measureMarks = null;
    }
    const measure = this.measure;
    if (!measure || !this.model) {
      this.circleGizmo.enabled = false;
      this.circleGizmo.getHelper().visible = false;
      if (this.circleGizmo.object) this.circleGizmo.detach();
      this.requestRender();
      return;
    }
    this.model.updateWorldMatrix(true, false);
    const world = this.circleMode ? [] : measure.points.map((p) => this.model!.localToWorld(p.clone()));
    const circle = this.circleMode ? this.circle : null;
    const gizmo = circle !== null;
    if (circle && !this.circleGizmo.dragging) this.circleHandle.position.copy(circle);
    this.circleGizmo.enabled = gizmo;
    this.circleGizmo.getHelper().visible = gizmo;
    if (gizmo && this.circleGizmo.object !== this.circleHandle) this.circleGizmo.attach(this.circleHandle);
    else if (!gizmo && this.circleGizmo.object) this.circleGizmo.detach();
    if (circle) {
      const r = this.circleRadius;
      const marks = new THREE.Group();
      marks.position.copy(circle);
      const rim = new THREE.LineLoop(
        new THREE.BufferGeometry().setFromPoints(
          Array.from({ length: 128 }, (_, i) => {
            const a = (i / 128) * Math.PI * 2;
            return new THREE.Vector3(Math.cos(a) * r, Math.sin(a) * r, 0);
          }),
        ),
        new THREE.LineBasicMaterial({ color: MEASURE_COLOR, depthTest: false }),
      );
      rim.renderOrder = 4;
      // The area, seen where it goes through the model.
      const disc = new THREE.Mesh(
        new THREE.CircleGeometry(r, 128),
        new THREE.MeshBasicMaterial({
          color: MEASURE_COLOR,
          transparent: true,
          opacity: 0.15,
          side: THREE.DoubleSide,
          depthWrite: false,
        }),
      );
      disc.renderOrder = 3;
      const spoke = new THREE.Line(
        new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(), new THREE.Vector3(r, 0, 0)]),
        new THREE.LineBasicMaterial({ color: MEASURE_COLOR, depthTest: false, transparent: true, opacity: 0.6 }),
      );
      spoke.renderOrder = 4;
      marks.add(rim, disc, spoke);
      this.measureMarks = marks;
      this.scene.add(marks);
    }
    if (world.length > 0) {
      const marks = new THREE.Group();
      const dot = new THREE.SphereGeometry(this.radius * 0.012, 16, 12);
      for (const p of world) {
        const mark = new THREE.Mesh(dot, new THREE.MeshBasicMaterial({ color: MEASURE_COLOR, depthTest: false }));
        mark.position.copy(p);
        mark.renderOrder = 4;
        marks.add(mark);
      }
      if (world.length === 2) {
        const line = new THREE.Line(
          new THREE.BufferGeometry().setFromPoints(world),
          new THREE.LineBasicMaterial({ color: MEASURE_COLOR, depthTest: false }),
        );
        line.renderOrder = 4;
        marks.add(line);
      }
      this.measureMarks = marks;
      this.scene.add(marks);
    }
    const [a, b] = world;
    measure.onchange({
      points: world.map((p) => p.toArray() as [number, number, number]),
      distance: b ? a.distanceTo(b) : null,
      delta: b ? (b.clone().sub(a).toArray().map(Math.abs) as [number, number, number]) : null,
      walls: this.circleMode ? [] : measure.points.map((p) => this.wallAt(p)),
      circle: circle ? { centre: circle.toArray() as [number, number, number], radius: this.circleRadius } : null,
    });
    this.requestRender();
  }

  private drillDown = (e: PointerEvent) => {
    // A press on a ring turns the model, even without moving.
    if (this.drill && !this.measure && e.button === 0 && !this.gizmo.axis) this.drillDownAt = { x: e.clientX, y: e.clientY };
  };

  private drillUp = (e: PointerEvent) => {
    const down = this.drillDownAt;
    this.drillDownAt = null;
    const drill = this.drill;
    // A drag turns the model; only a click drills.
    if (!drill || !down || e.button !== 0 || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return;
    const spot = this.drillSpot(e.clientX, e.clientY);
    if (spot) drill.onhole(this.drillFrom(spot.point, spot.normal, drill));
  };

  private drillLeave = () => {
    if (!this.drill) return;
    this.drillAt = null;
    this.ring.visible = false;
    this.requestRender();
  };

  private drillStep() {
    const drill = this.drill;
    const spot = drill && this.drillAt ? this.drillSpot(this.drillAt.x, this.drillAt.y) : null;
    if (!drill || !spot) {
      this.ring.visible = false;
      this.requestRender();
      return;
    }
    // Lying on the surface, the size of the hole.
    this.ring.position.copy(spot.point).addScaledVector(spot.normal, 0.05);
    this.ring.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), spot.normal);
    this.ring.scale.setScalar(drill.diameter / 2);
    this.ring.visible = true;
    this.requestRender();
  }

  /**
   * The point of the model under the pointer and the surface's normal there,
   * facing the camera, in world coordinates: the mean of the triangles' normals
   * around the point, so a hole goes in square to the surface, not to a facet.
   */
  private drillSpot(x: number, y: number): { point: THREE.Vector3; normal: THREE.Vector3 } | null {
    const body = this.body;
    const point = this.surfaceAt(x, y);
    if (!body || !point || !this.drill) return null;
    const positions = body.geometry.getAttribute('position').array as Float32Array;
    this.triangleGrid ??= new TriangleGrid(positions);
    body.updateWorldMatrix(true, false);
    const local = body.worldToLocal(point.clone());
    const toCamera = this.camera.position.clone().sub(point);
    const normals = new THREE.Matrix3().getNormalMatrix(body.matrixWorld);
    const sum = new THREE.Vector3();
    const [a, b, c, n] = [new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3()];
    const reach = Math.max(this.drill.diameter / 2, 0.3);
    for (const radius of [reach, reach * 4]) {
      this.triangleGrid.near(local.toArray() as [number, number, number], radius, this.scale.toArray() as [number, number, number], (t) => {
        a.fromArray(positions, t * 9);
        b.fromArray(positions, t * 9 + 3);
        c.fromArray(positions, t * 9 + 6);
        // Area-weighted, as the cross product's length is twice the area.
        n.subVectors(b, a).cross(c.sub(a)).applyMatrix3(normals);
        sum.addScaledVector(n, n.dot(toCamera) < 0 ? -1 : 1);
      });
      if (sum.lengthSq() > 0) break;
    }
    if (sum.lengthSq() === 0) return null;
    return { point, normal: sum.normalize() };
  }

  /**
   * A hole drilled at `point` (world) straight in against `normal`: it goes on to the
   * first cavity of the hollowing within `depth` mm and just into it, or `depth` mm
   * deep when none is that close. Given in the model's coordinates.
   */
  private drillFrom(point: THREE.Vector3, normal: THREE.Vector3, drill: { diameter: number; depth: number }): Hole {
    const inward = normal.clone().negate();
    let length = drill.depth;
    let cavity: number | null = null;
    if (this.hollow) {
      this.hollow.updateWorldMatrix(true, false);
      const caster = new THREE.Raycaster(point.clone().addScaledVector(inward, 1e-3), inward, 0, drill.depth);
      const material = this.hollow.material as THREE.Material;
      const side = material.side;
      // Cavity walls face either way.
      material.side = THREE.DoubleSide;
      const hit = caster.intersectObject(this.hollow, false)[0];
      material.side = side;
      if (hit?.faceIndex != null) {
        length = hit.distance + HOLE_INTO_CAVITY;
        let first = 0;
        cavity = this.runs.find((run) => (first += run.triangles) > hit.faceIndex!)?.cavity ?? null;
      }
    }
    const model = this.model!;
    model.updateWorldMatrix(true, false);
    const at = model.worldToLocal(point.clone());
    const end = model.worldToLocal(point.clone().addScaledVector(inward, length));
    const dir = end.clone().sub(at);
    return {
      at: at.toArray() as [number, number, number],
      dir: dir.clone().normalize().toArray() as [number, number, number],
      length: dir.length(),
      diameter: drill.diameter,
      cavity,
    };
  }

  /** Paints the triangles of the model within `radius` mm of `point` into `part`. */
  private paintAt(point: THREE.Vector3, radius: number, part: number) {
    const body = this.body;
    const labels = this.segments;
    if (!body || !labels) return;
    const positions = body.geometry.getAttribute('position').array as Float32Array;
    this.triangleGrid ??= new TriangleGrid(positions);
    body.updateWorldMatrix(true, false);
    const local = body.worldToLocal(point.clone());
    const scale = this.scale.toArray() as [number, number, number];
    const changed: number[] = [];
    this.triangleGrid.near(local.toArray() as [number, number, number], radius, scale, (t) => {
      if (labels[t] === part) return;
      labels[t] = part;
      changed.push(t);
    });
    if (changed.length > 0) this.recolor(changed);
  }

  private clearModel() {
    this.clearSplit();
    this.pieces = null;
    this.sections.clear();
    this.cuts = [];
    this.placeCuts();
    this.setRepair(null);
    this.setRepaired(null);
    this.setHoles([]);
    this.setOrientSphere(null);
    this.setOrientMap(null);
    this.setThicknessMap(null, null);
    if (this.measure) this.measure.points = [];
    if (this.model) {
      this.scene.remove(this.model);
      for (const child of this.model.children as THREE.Mesh[]) disposeMesh(child);
      this.model = null;
      this.hollow = null;
      this.hollowData = null;
      this.body = null;
      this.existing = null;
      this.bodyPositions = null;
      this.supports = [];
    }
    if (this.bed) {
      this.scene.remove(this.bed);
      this.bed.dispose();
      this.bed = null;
    }
  }

  private viewDir(): THREE.Vector3 {
    return this.axisView ? AXIS_DIR[this.axisView] : VIEW_DIR;
  }

  /**
   * Looks straight along an axis, flat (2D), keeping the zoom; turning by hand
   * leaves it (`onview` hears of it, the flat view stays).
   */
  viewAlong(view: AxisView) {
    this.axisView = view;
    this.setFlat(true);
    const target = this.controls.target;
    const distance = this.camera.position.distanceTo(target);
    this.camera.position.copy(target).addScaledVector(AXIS_DIR[view], distance);
    this.controls.update();
    this.onview?.(view, true);
    this.requestRender();
  }

  /** Flat (2D, as good as orthographic) or in perspective, the model the same size on screen. */
  setFlat(on: boolean) {
    const fov = on ? FLAT_FOV : FOV;
    if (this.camera.fov !== fov) {
      const half = (f: number) => Math.tan(THREE.MathUtils.degToRad(f / 2));
      // Farther away by as much as the view narrows.
      const k = half(this.camera.fov) / half(fov);
      const target = this.controls.target;
      const offset = this.camera.position.clone().sub(target).multiplyScalar(k);
      this.camera.fov = fov;
      this.camera.position.copy(target).add(offset);
      this.camera.near *= k;
      this.camera.far *= k;
      this.camera.updateProjectionMatrix();
      this.controls.minDistance *= k;
      this.controls.maxDistance *= k;
      this.controls.update();
    }
    this.onview?.(this.axisView, on);
    this.requestRender();
  }

  /** Who hears which axis the camera looks along (null once turned by hand) and whether it is flat. */
  setViewListener(onview: ((view: AxisView | null, flat: boolean) => void) | null) {
    this.onview = onview;
  }

  private fitCanvas() {
    const host = this.canvas.parentElement ?? this.canvas;
    const { clientWidth: w, clientHeight: h } = host;
    if (w === 0 || h === 0) return;
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.requestRender();
  }

  private requestRender() {
    if (this.frameRequest) return;
    this.frameRequest = requestAnimationFrame(() => {
      this.frameRequest = 0;
      // While damping, update() emits 'change' again and schedules the next frame.
      this.controls.update();
      this.renderer.render(this.scene, this.camera);
    });
  }
}

type Triple = [number, number, number];

/** A plane of the Cut mode, in the file's coordinates; it cuts the loops within `radius` mm of `origin`. */
export interface SceneCut {
  id: number;
  origin: Triple;
  normal: Triple;
  radius: number;
  /** Left out of the cutting: drawn dim. */
  off?: boolean;
  /** Where its pin was put (file's coordinates, onto the plane) and how wide, mm. */
  pin?: { at: Triple; width: number } | null;
}

/** A cut drawn across the model: a plane through the drawn line and the eye. */
export type KnifeCut = Pick<SceneCut, 'origin' | 'normal' | 'radius'>;

/** Discs and sections of the cuts, and the one picked. */
const CUT_COLOR = 0xf59e0b;
const CUT_SELECTED = 0xffd60a;
const CUT_OFF = 0x8a93a6;

/** Inner wall of the hollowing, when its cavities are not shown. */
const HOLLOW_COLOR = 0xd9a066;

/** Color of the part `index` of a segmentation; the panel lists them alike. */
export const segmentColor = (index: number) => `hsl(${Math.round((index * 137.508 + 200) % 360)}, 55%, 60%)`;

/** Color of the cavity `index` of a hollowing; the panel lists them alike. */
export const cavityColor = (index: number) => `hsl(${Math.round((index * 137.508 + 20) % 360)}, 80%, 58%)`;

/** A run of triangles of one cavity. */
type Run = { cavity: number; triangles: number };

/**
 * The inner wall without the filled cavities, and the runs of triangles left. Each
 * cavity is a closed surface of its own, so dropping one leaves the rest intact.
 */
function openCavities(
  { data, cavities }: { data: MeshData; cavities: number[] },
  filled: Set<number>,
): { data: MeshData; runs: Run[] } {
  if (filled.size === 0) {
    return { data, runs: cavities.map((triangles, cavity) => ({ cavity, triangles })) };
  }
  const runs: Run[] = [];
  const parts: Float32Array[] = [];
  let start = 0;
  cavities.forEach((triangles, cavity) => {
    if (!filled.has(cavity)) {
      runs.push({ cavity, triangles });
      parts.push(data.positions.subarray(start * 9, (start + triangles) * 9));
    }
    start += triangles;
  });
  const total = runs.reduce((n, r) => n + r.triangles, 0);
  const positions = new Float32Array(total * 9);
  let offset = 0;
  for (const part of parts) {
    positions.set(part, offset);
    offset += part.length;
  }
  return { data: { ...data, triangles: total, positions }, runs };
}

/**
 * A hole drilled in the view: from `at` on the surface `length` along `dir` (unit),
 * in the model's coordinates; `cavity` is the cavity of the hollowing it drains.
 */
export interface Hole {
  at: [number, number, number];
  dir: [number, number, number];
  length: number;
  diameter: number;
  cavity: number | null;
}

/** Holes cut through the model on screen at most; the rest are only marked. */
export const MAX_CUT_HOLES = 32;

/**
 * Makes `material` leave out what lies inside the holes in `uniforms` (in the
 * model's coordinates, as its mesh is): each hole a cylinder from just outside the
 * surface (`holeSize.z`) to its end (`holeSize.y`), `holeSize.x` wide.
 */
function cutHoles(material: THREE.Material, uniforms: Record<string, THREE.IUniform>) {
  material.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, uniforms);
    shader.vertexShader = shader.vertexShader
      .replace('#include <common>', '#include <common>\nvarying vec3 vHoleLocal;')
      .replace('#include <begin_vertex>', '#include <begin_vertex>\nvHoleLocal = transformed;');
    shader.fragmentShader = shader.fragmentShader
      .replace(
        '#include <common>',
        `#include <common>
varying vec3 vHoleLocal;
uniform int holeCount;
uniform vec3 holeAt[${MAX_CUT_HOLES}];
uniform vec3 holeDir[${MAX_CUT_HOLES}];
uniform vec3 holeSize[${MAX_CUT_HOLES}];`,
      )
      .replace(
        'void main() {',
        `void main() {
  for (int i = 0; i < ${MAX_CUT_HOLES}; i++) {
    if (i >= holeCount) break;
    vec3 d = vHoleLocal - holeAt[i];
    float along = dot(d, holeDir[i]);
    if (along > -holeSize[i].z && along < holeSize[i].y) {
      vec3 across = d - along * holeDir[i];
      if (dot(across, across) < holeSize[i].x * holeSize[i].x) discard;
    }
  }`,
      );
  };
  material.customProgramCacheKey = () => 'holes';
  material.needsUpdate = true;
}

/** How far a hole starts outside the surface, so its mouth shows, and goes on into the cavity, in mm. */
const HOLE_LIP = 0.3;
const HOLE_INTO_CAVITY = 0.5;
const HOLE_COLOR = 0x1c2026;
const HOLE_BRIGHT = 0xffd60a;
/** A hole that reaches no cavity. */
const HOLE_BLIND = 0xe5484d;

/** Problem triangles, edges and the box around a shell in the Repair action. */
const PROBLEM = new THREE.Color(0xe5484d);
const OPEN_EDGE = 0xff8a00;
const NON_MANIFOLD_EDGE = 0xd946ef;
const PROBLEM_BOX = 0xffd60a;

/** What cavities left out of a selection fade towards. */
const DIMMED = new THREE.Color(0x3a404c);

/**
 * Per-vertex colors: each run of triangles in the color of its cavity, faded when
 * a selection leaves it out.
 */
function cavityColors(triangles: number, runs: Run[], selected: Set<number> | null = null): THREE.BufferAttribute {
  const colors = new Float32Array(triangles * 9).fill(1);
  const color = new THREE.Color();
  let start = 0;
  runs.forEach(({ cavity, triangles: count }) => {
    color.set(cavityColor(cavity));
    if (selected && !selected.has(cavity)) color.lerp(DIMMED, 0.75);
    const end = Math.min(triangles, start + count) * 3;
    for (let v = start * 3; v < end; v++) {
      colors[v * 3] = color.r;
      colors[v * 3 + 1] = color.g;
      colors[v * 3 + 2] = color.b;
    }
    start += count;
  });
  return new THREE.BufferAttribute(colors, 3);
}

/** Marks of `orient-map/...` (as `omo_core::orient`): by an island, inside a suction cup. */
export const ORIENT_ISLAND = 250;
export const ORIENT_CUP = 251;
const ISLAND_COLOR = new THREE.Color(0xff1f1f);
/** Walls too thin to print, a deeper red than the ramp's. */
const THIN_COLOR = new THREE.Color(0xd4002a);
const MEASURE_COLOR = 0x22d3ee;

/** What `setMeasure` reports: points in world mm, the distance and gaps per axis once two, the wall at each. */
export interface Measure {
  points: [number, number, number][];
  distance: number | null;
  delta: [number, number, number] | null;
  walls: (number | null)[];
  /** The circle, in circle mode once placed: centre in world mm, radius in mm. */
  circle: { centre: [number, number, number]; radius: number } | null;
}
const CUP_COLOR = new THREE.Color(0xa855f7);

/** Green (0) through yellow and orange to red (1), as the impact map. */
function rampColor(color: THREE.Color, t: number) {
  const last = IMPACT_RAMP.length - 1;
  const x = Math.min(1, Math.max(0, t)) * last;
  const i = Math.min(last - 1, Math.floor(x));
  color.copy(IMPACT_RAMP[i]).lerp(IMPACT_RAMP[i + 1], x - i);
}

/** The turn (degrees about X, Y and Z, in that order) that lays `down` of the scaled model on the plate. */
export function turnFacingDown(down: [number, number, number]): [number, number, number] {
  const q = new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(...down).normalize(), new THREE.Vector3(0, 0, -1));
  const e = new THREE.Euler().setFromQuaternion(q, 'XYZ');
  return [e.x, e.y, e.z].map((r) => Math.round(THREE.MathUtils.radToDeg(r) * 10) / 10) as [number, number, number];
}

/** Dry walls, green: liquid runs off them; and the ramp of liquid from shallow to deepest. */
const DRY = new THREE.Color(0x2fbf71);
const POOL_RAMP = [0xffe14d, 0xff8c1a, 0xff2d2d, 0xff1aa8].map((c) => new THREE.Color(c));

/** Heat map of pooled liquid: dry walls green, the rest from yellow through red to magenta, deepest. */
function poolColors(depths: Float32Array): THREE.BufferAttribute {
  let deepest = 0;
  for (const d of depths) deepest = Math.max(deepest, d);
  const colors = new Float32Array(depths.length * 3);
  const color = new THREE.Color();
  const last = POOL_RAMP.length - 1;
  for (let c = 0; c < depths.length; c++) {
    if (depths[c] < FILM) {
      color.copy(DRY);
    } else {
      const t = Math.sqrt(depths[c] / deepest) * last;
      const i = Math.min(last - 1, Math.floor(t));
      color.copy(POOL_RAMP[i]).lerp(POOL_RAMP[i + 1], t - i);
    }
    colors[c * 3] = color.r;
    colors[c * 3 + 1] = color.g;
    colors[c * 3 + 2] = color.b;
  }
  return new THREE.BufferAttribute(colors, 3);
}

/** From no use to the most liquid let out, for the map of where a hole does most. */
const IMPACT_RAMP = [0x2fbf71, 0xb8e04a, 0xffd60a, 0xff8c1a, 0xff1f1f].map((c) => new THREE.Color(c));

/** Heat map of a hole's impact: green where it lets nothing out, red where it lets out the most. */
function impactColors(impact: Float32Array): THREE.BufferAttribute {
  let most = 0;
  for (const v of impact) most = Math.max(most, v);
  const colors = new Float32Array(impact.length * 3);
  const color = new THREE.Color();
  const last = IMPACT_RAMP.length - 1;
  for (let c = 0; c < impact.length; c++) {
    // Square root, so the smaller pools still stand out next to the largest.
    const t = most > 0 ? Math.sqrt(impact[c] / most) * last : 0;
    const i = Math.min(last - 1, Math.floor(t));
    color.copy(IMPACT_RAMP[i]).lerp(IMPACT_RAMP[i + 1], t - i);
    colors[c * 3] = color.r;
    colors[c * 3 + 1] = color.g;
    colors[c * 3 + 2] = color.b;
  }
  return new THREE.BufferAttribute(colors, 3);
}

function disposeMesh(mesh: THREE.Mesh) {
  mesh.geometry.dispose();
  (mesh.material as THREE.Material).dispose();
  // The section pass shares the geometry.
  for (const pass of mesh.children as THREE.Mesh[]) (pass.material as THREE.Material).dispose();
}

/** Part of a triangle cut through when a cut was moved, replaced by its pieces. */
export const CUT_THROUGH = 0xffff;

/** One index per part over the shared positions, in the triangles' own order (`into` maps labels to parts). */
function partIndices(labels: ArrayLike<number>, into: (label: number) => number): Map<number, Uint32Array> {
  const count = new Map<number, number>();
  for (let t = 0; t < labels.length; t++) {
    if (labels[t] === CUT_THROUGH) continue;
    const part = into(labels[t]);
    count.set(part, (count.get(part) ?? 0) + 1);
  }
  const indices = new Map<number, { index: Uint32Array; at: number }>();
  for (const [part, n] of count) indices.set(part, { index: new Uint32Array(n * 3), at: 0 });
  for (let t = 0; t < labels.length; t++) {
    if (labels[t] === CUT_THROUGH) continue;
    const entry = indices.get(into(labels[t]))!;
    entry.index[entry.at++] = t * 3;
    entry.index[entry.at++] = t * 3 + 1;
    entry.index[entry.at++] = t * 3 + 2;
  }
  return new Map([...indices].map(([part, { index }]) => [part, index]));
}

/** Time the parts take to move apart or together, in ms. */
const SPLIT_MS = 650;

/** Clip plane constant that keeps everything. */
const OFF = 1e6;

function meshOf(data: MeshData, color: string | number, clip: THREE.Plane): THREE.Mesh {
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(data.positions, 3));
  const own = new THREE.Box3(new THREE.Vector3(...data.min), new THREE.Vector3(...data.max));
  geometry.boundingBox = own;
  geometry.boundingSphere = own.getBoundingSphere(new THREE.Sphere());
  const material = new THREE.MeshStandardMaterial({
    color,
    roughness: 0.7,
    metalness: 0.05,
    // Normals are not sent: shade from screen-space derivatives.
    flatShading: true,
    // STL winding is often inconsistent.
    side: THREE.DoubleSide,
    clippingPlanes: [clip],
  });
  const mesh = new THREE.Mesh(geometry, material);
  mesh.add(sectionPass(geometry, clip));
  return mesh;
}

/**
 * Marks the section of the layer preview in the stencil. Every face left below the
 * cut flips the low bit where it is drawn, ignoring depth: a ray that meets the cut
 * plane inside a closed mesh crosses what is left of its surface an odd number of
 * times. Counting crossings, unlike front and back faces, does not depend on winding.
 */
function sectionPass(geometry: THREE.BufferGeometry, clip: THREE.Plane): THREE.Mesh {
  const pass = new THREE.Mesh(
    geometry,
    new THREE.MeshBasicMaterial({
      side: THREE.DoubleSide,
      clippingPlanes: [clip],
      colorWrite: false,
      depthWrite: false,
      depthTest: false,
      stencilWrite: true,
      stencilWriteMask: 1,
      stencilFunc: THREE.AlwaysStencilFunc,
      stencilFail: THREE.InvertStencilOp,
      stencilZFail: THREE.InvertStencilOp,
      stencilZPass: THREE.InvertStencilOp,
    }),
  );
  pass.renderOrder = 1;
  return pass;
}

