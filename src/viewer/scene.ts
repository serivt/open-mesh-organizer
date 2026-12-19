// three.js scene for the viewer: Z up, model resting on a build plate grid,
// flat shading, orbit controls, rendering only when something changes.

import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import type { MeshData } from './meshData';

/** Same viewing direction as the CPU thumbnails, so the first view matches. */
const VIEW_DIR = new THREE.Vector3(0.62, -1, 0.72).normalize();
const FOV = 35;

export class ModelScene {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(FOV, 1, 0.1, 1000);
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
  /** Runs of triangles of the cavities on screen, in the order of the inner wall. */
  private runs: Run[] = [];
  /** Cavities picked to fill; the others are dimmed. Null when not picking. */
  private selected: Set<number> | null = null;
  /** The model see-through, with each cavity of the hollowing in its color. */
  private xray = false;
  /** The model's own mesh when it is a single part, to paint its segments on. */
  private body: THREE.Mesh | null = null;
  /** Part of each triangle of `body`, from the segmentation preview. */
  private segments: Uint16Array | null = null;
  private showSegments = false;
  /** The parts of the segmentation brought out (by the part they were merged into); the others dim. Null: all alike. */
  private bright: Set<number> | null = null;
  /** The part each part of the segmentation was merged into (itself when not merged). */
  private merged: number[] = [];
  /** Called with the height of the model above the bed whenever it is placed. */
  onHeight: ((height: number) => void) | null = null;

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
    // Each model starts whole and at its own size.
    this.scale.set(1, 1, 1);
    this.cut = null;
    this.xray = false;
    this.segments = null;

    this.model = new THREE.Group();
    for (const { data, color } of parts) {
      const mesh = meshOf(data, color ?? 0x8fa1bd, this.clip);
      this.model.add(mesh);
      this.body = parts.length === 1 ? mesh : null;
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

  /** Rests the model on the bed, centred, at the current scale. */
  private place() {
    if (!this.model) return;
    const box = this.fileBox;
    const center = new THREE.Vector3((box.min.x + box.max.x) / 2, (box.min.y + box.max.y) / 2, box.min.z);
    this.model.scale.copy(this.scale);
    this.model.position.copy(center).multiply(this.scale).negate();
    const size = box.getSize(new THREE.Vector3()).multiply(this.scale);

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
    // The section passes cost a second draw of the model, so only while cutting.
    for (const mesh of this.model?.children ?? []) for (const pass of mesh.children) pass.visible = on;
    this.requestRender();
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
    this.hollow.geometry.setAttribute('color', cavityColors(triangles, this.runs, this.selected));
    this.requestRender();
  }

  /** Fills the cavities of the hollowing at `indices` back to solid; the rest stay hollow. */
  setFilled(indices: number[]) {
    this.filled = new Set(indices);
    this.buildHollow();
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
      this.runs = kept.runs;
      this.hollow.geometry.setAttribute('color', cavityColors(kept.data.triangles, kept.runs, this.selected));
      for (const pass of this.hollow.children) pass.visible = this.cap.visible;
      this.model.add(this.hollow);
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
    if (!body) return;
    const material = body.material as THREE.MeshStandardMaterial;
    const labels = this.segments;
    const triangles = body.geometry.getAttribute('position').count / 3;
    const on = this.showSegments && labels !== null && labels.length === triangles;
    if (on) {
      const palette = new Map<number, THREE.Color>();
      // Repainted on every hover: reuse the buffer rather than allocate one per move.
      const current = body.geometry.getAttribute('color') as THREE.BufferAttribute | undefined;
      const attribute =
        current && current.count === triangles * 3
          ? current
          : new THREE.BufferAttribute(new Float32Array(triangles * 9), 3);
      const colors = attribute.array as Float32Array;
      for (let t = 0; t < triangles; t++) {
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

  /**
   * Shows the cavities of the hollowing: the model turns see-through and each
   * cavity takes its color (`cavityColor`).
   */
  setCavitiesVisible(visible: boolean) {
    this.xray = visible;
    for (const mesh of (this.model?.children ?? []) as THREE.Mesh[]) {
      const material = mesh.material as THREE.MeshStandardMaterial;
      if (mesh === this.hollow) {
        material.vertexColors = visible;
        material.color.set(visible ? 0xffffff : HOLLOW_COLOR);
      } else {
        material.transparent = visible;
        material.opacity = visible ? 0.18 : 1;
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

  /** Points the camera at the whole model from the default angle. */
  frame() {
    const distance = (this.radius / Math.sin(THREE.MathUtils.degToRad(FOV / 2))) * 1.05;
    const target = new THREE.Vector3(0, 0, this.height / 2);
    this.camera.position.copy(target).addScaledVector(VIEW_DIR, distance);
    this.camera.near = distance / 200;
    this.camera.far = distance * 50;
    this.camera.updateProjectionMatrix();
    this.controls.target.copy(target);
    this.controls.minDistance = this.radius * 0.05;
    this.controls.maxDistance = distance * 10;
    this.controls.update();
    this.requestRender();
  }

  dispose() {
    cancelAnimationFrame(this.frameRequest);
    this.resize.disconnect();
    this.controls.dispose();
    this.clearModel();
    this.cap.geometry.dispose();
    (this.cap.material as THREE.Material).dispose();
    this.renderer.dispose();
  }

  private clearModel() {
    if (this.model) {
      this.scene.remove(this.model);
      for (const child of this.model.children as THREE.Mesh[]) disposeMesh(child);
      this.model = null;
      this.hollow = null;
      this.hollowData = null;
      this.body = null;
      this.supports = [];
    }
    if (this.bed) {
      this.scene.remove(this.bed);
      this.bed.dispose();
      this.bed = null;
    }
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

function disposeMesh(mesh: THREE.Mesh) {
  mesh.geometry.dispose();
  (mesh.material as THREE.Material).dispose();
  // The section pass shares the geometry.
  for (const pass of mesh.children as THREE.Mesh[]) (pass.material as THREE.Material).dispose();
}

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

