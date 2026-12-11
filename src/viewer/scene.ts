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
  private resize: ResizeObserver;
  private frameRequest = 0;
  private height = 0;
  private radius = 1;

  constructor(private canvas: HTMLCanvasElement) {
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));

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
    const size = box.getSize(new THREE.Vector3());
    const center = new THREE.Vector3((box.min.x + box.max.x) / 2, (box.min.y + box.max.y) / 2, box.min.z);

    this.model = new THREE.Group();
    for (const { data, color } of parts) {
      this.model.add(meshOf(data, color ?? 0x8fa1bd));
      if (data.supports) {
        const supports = meshOf(data.supports, 0xc4cad4);
        supports.visible = this.showSupports;
        this.supports.push(supports);
        this.model.add(supports);
      }
    }
    // Rest the model on the bed, centred.
    this.model.position.set(-center.x, -center.y, -center.z);
    this.scene.add(this.model);

    // 10 mm grid squares, comfortably larger than the footprint.
    const span = Math.max(20, Math.ceil((Math.max(size.x, size.y) * 1.6) / 10) * 10);
    this.bed = new THREE.GridHelper(span, span / 10, 0x7a8599, 0x4a5262);
    this.bed.rotateX(Math.PI / 2);
    const bedMaterial = this.bed.material as THREE.Material;
    bedMaterial.transparent = true;
    bedMaterial.opacity = 0.45;
    this.scene.add(this.bed);

    this.height = size.z;
    this.radius = Math.max(box.getBoundingSphere(new THREE.Sphere()).radius, 1);
    this.frame();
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
    this.renderer.dispose();
  }

  private clearModel() {
    if (this.model) {
      this.scene.remove(this.model);
      for (const child of this.model.children as THREE.Mesh[]) {
        child.geometry.dispose();
        (child.material as THREE.Material).dispose();
      }
      this.model = null;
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

function meshOf(data: MeshData, color: string | number): THREE.Mesh {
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
  });
  return new THREE.Mesh(geometry, material);
}
