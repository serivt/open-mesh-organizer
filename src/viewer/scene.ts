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
  private model: THREE.Mesh | null = null;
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
    this.clearModel();
    const [sx, sy, sz] = [0, 1, 2].map((i) => data.max[i] - data.min[i]);
    const center = new THREE.Vector3(
      (data.min[0] + data.max[0]) / 2,
      (data.min[1] + data.max[1]) / 2,
      data.min[2],
    );

    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.BufferAttribute(data.positions, 3));
    // Bounds come from Rust; scanning millions of vertices again here is wasted time.
    const box = new THREE.Box3(new THREE.Vector3(...data.min), new THREE.Vector3(...data.max));
    geometry.boundingBox = box;
    geometry.boundingSphere = box.getBoundingSphere(new THREE.Sphere());

    const material = new THREE.MeshStandardMaterial({
      color: 0x8fa1bd,
      roughness: 0.7,
      metalness: 0.05,
      // Normals are not sent: shade from screen-space derivatives.
      flatShading: true,
      // STL winding is often inconsistent.
      side: THREE.DoubleSide,
    });
    this.model = new THREE.Mesh(geometry, material);
    // Rest the model on the bed, centred.
    this.model.position.set(-center.x, -center.y, -center.z);
    this.scene.add(this.model);

    // 10 mm grid squares, comfortably larger than the footprint.
    const span = Math.max(20, Math.ceil((Math.max(sx, sy) * 1.6) / 10) * 10);
    this.bed = new THREE.GridHelper(span, span / 10, 0x7a8599, 0x4a5262);
    this.bed.rotateX(Math.PI / 2);
    const bedMaterial = this.bed.material as THREE.Material;
    bedMaterial.transparent = true;
    bedMaterial.opacity = 0.45;
    this.scene.add(this.bed);

    this.height = sz;
    this.radius = Math.max(box.getBoundingSphere(new THREE.Sphere()).radius, 1);
    this.frame();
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
      this.model.geometry.dispose();
      (this.model.material as THREE.Material).dispose();
      this.model = null;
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
