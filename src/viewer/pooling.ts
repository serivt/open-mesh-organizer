// Where liquid left in the cavities of a hollowing would pool, with gravity
// straight down the scene: for each point of a cavity's wall, how deep the liquid
// above it stays once everything that can has run out of the drain holes.
//
// The wall is welded into a graph of corners. Liquid at a corner runs out if a path
// leads from it to a drain never climbing above some level; the lowest such level
// over all paths (a minimax path, found by flooding from the drains in order of
// height) is where the liquid stands there. Its depth is that level minus the
// corner's height. A cavity without a drain keeps all its liquid, up to its top.
// Paths follow the wall, not the open cavity, which is close enough for walls that
// follow the model's shape.

export interface Pooling {
  /** Depth of liquid over each corner of the wall's triangles, in mm (3 per triangle). */
  depths: Float32Array;
  /** Deepest pool per cavity, in mm; 0 when it drains fully. */
  deepest: number[];
  /** The bottom of each pool, where a hole drains it all, deepest first. */
  spots: PoolSpot[];
}

/** The lowest point of one pool, in the wall's coordinates. */
export interface PoolSpot {
  at: [number, number, number];
  depth: number;
  cavity: number;
}

/** Liquid shallower than this (mm) is a film, not a pool. */
export const FILM = 0.1;
/** Pools worth a hole: deeper than this (mm), and at most this many. */
const SPOT_DEPTH = 0.3;
const MAX_SPOTS = 12;

/** A hole's end inside a cavity, in the wall's coordinates, and how far around it drains. */
export interface Drain {
  at: [number, number, number];
  radius: number;
}

/**
 * `positions`: 9 floats per triangle of the cavity walls, in the model's
 * coordinates; `runs`: triangles per cavity, in order; `matrix`: the model's world
 * matrix (column-major), so heights are measured up the scene, as printed.
 */
export function pool(
  positions: Float32Array,
  runs: { cavity: number; triangles: number }[],
  matrix: ArrayLike<number>,
  drains: Drain[],
): Pooling {
  const corners = positions.length / 3;
  // Weld corners that coincide.
  const ids = new Map<string, number>();
  const corner = new Int32Array(corners);
  const height: number[] = [];
  const point: number[] = [];
  for (let c = 0; c < corners; c++) {
    const [x, y, z] = [positions[c * 3], positions[c * 3 + 1], positions[c * 3 + 2]];
    const key = `${Math.round(x * 1e4)},${Math.round(y * 1e4)},${Math.round(z * 1e4)}`;
    let id = ids.get(key);
    if (id === undefined) {
      id = height.length;
      ids.set(key, id);
      height.push(matrix[2] * x + matrix[6] * y + matrix[10] * z + matrix[14]);
      point.push(x, y, z);
    }
    corner[c] = id;
  }
  const count = height.length;

  // Neighbours of each corner along the triangles' edges, packed.
  const degree = new Uint32Array(count + 1);
  for (let t = 0; t < corners / 3; t++) {
    for (let k = 0; k < 3; k++) degree[corner[t * 3 + k] + 1] += 2;
  }
  for (let v = 0; v < count; v++) degree[v + 1] += degree[v];
  const fill = degree.slice(0, count);
  const next = new Uint32Array(degree[count]);
  for (let t = 0; t < corners / 3; t++) {
    for (let k = 0; k < 3; k++) {
      const a = corner[t * 3 + k];
      next[fill[a]++] = corner[t * 3 + ((k + 1) % 3)];
      next[fill[a]++] = corner[t * 3 + ((k + 2) % 3)];
    }
  }

  // The cavity of each corner, and the top of each cavity.
  const cavityOf = new Int32Array(count);
  const top = new Map<number, number>();
  let t0 = 0;
  for (const run of runs) {
    for (let t = t0; t < t0 + run.triangles; t++) {
      for (let k = 0; k < 3; k++) {
        const v = corner[t * 3 + k];
        cavityOf[v] = run.cavity;
        top.set(run.cavity, Math.max(top.get(run.cavity) ?? -Infinity, height[v]));
      }
    }
    t0 += run.triangles;
  }

  // Flood from the drains, lowest level first.
  const level = new Float64Array(count).fill(Infinity);
  const heap = new Heap(count);
  for (const drain of drains) {
    let nearest = -1;
    let best = Infinity;
    for (let v = 0; v < count; v++) {
      const d = Math.hypot(point[v * 3] - drain.at[0], point[v * 3 + 1] - drain.at[1], point[v * 3 + 2] - drain.at[2]);
      if (d <= drain.radius) seed(v);
      if (d < best) [best, nearest] = [d, v];
    }
    // A hole narrower than the wall's triangles still drains at its nearest corner.
    if (nearest >= 0 && best <= drain.radius * 4) seed(nearest);
  }
  function seed(v: number) {
    if (height[v] < level[v]) {
      level[v] = height[v];
      heap.push(v, height[v]);
    }
  }
  while (heap.size > 0) {
    const v = heap.pop();
    for (let i = degree[v]; i < degree[v + 1]; i++) {
      const u = next[i];
      const w = Math.max(level[v], height[u]);
      if (w < level[u]) {
        level[u] = w;
        heap.push(u, w);
      }
    }
  }

  const depthOf = new Float32Array(count);
  const deepest: number[] = [];
  for (let v = 0; v < count; v++) {
    const cavity = cavityOf[v];
    const stands = level[v] === Infinity ? (top.get(cavity) ?? height[v]) : level[v];
    depthOf[v] = Math.max(0, stands - height[v]);
    deepest[cavity] = Math.max(deepest[cavity] ?? 0, depthOf[v]);
  }
  const depths = new Float32Array(corners);
  for (let c = 0; c < corners; c++) depths[c] = depthOf[corner[c]];

  // Each pool (wet corners joined by edges) and its deepest corner.
  const seen = new Uint8Array(count);
  const spots: PoolSpot[] = [];
  for (let start = 0; start < count; start++) {
    if (seen[start] || depthOf[start] < FILM) continue;
    seen[start] = 1;
    let bottom = start;
    const stack = [start];
    while (stack.length > 0) {
      const v = stack.pop()!;
      if (depthOf[v] > depthOf[bottom]) bottom = v;
      for (let i = degree[v]; i < degree[v + 1]; i++) {
        const u = next[i];
        if (!seen[u] && depthOf[u] >= FILM) {
          seen[u] = 1;
          stack.push(u);
        }
      }
    }
    if (depthOf[bottom] >= SPOT_DEPTH) {
      spots.push({
        at: [point[bottom * 3], point[bottom * 3 + 1], point[bottom * 3 + 2]],
        depth: depthOf[bottom],
        cavity: cavityOf[bottom],
      });
    }
  }
  spots.sort((a, b) => b.depth - a.depth);
  return { depths, deepest, spots: spots.slice(0, MAX_SPOTS) };
}

/** Binary min-heap of corners by level; a corner may be in it more than once, stale ones are skipped. */
class Heap {
  private items: number[] = [];
  private keys: number[] = [];
  private best: Float64Array;

  constructor(count: number) {
    this.best = new Float64Array(count).fill(Infinity);
  }

  get size() {
    this.dropStale();
    return this.items.length;
  }

  push(item: number, key: number) {
    this.best[item] = key;
    this.items.push(item);
    this.keys.push(key);
    let i = this.items.length - 1;
    while (i > 0) {
      const parent = (i - 1) >> 1;
      if (this.keys[parent] <= this.keys[i]) break;
      this.swap(i, parent);
      i = parent;
    }
  }

  pop(): number {
    this.dropStale();
    const item = this.items[0];
    this.remove();
    return item;
  }

  private dropStale() {
    while (this.items.length > 0 && this.keys[0] > this.best[this.items[0]]) this.remove();
  }

  private remove() {
    const last = this.items.length - 1;
    this.swap(0, last);
    this.items.pop();
    this.keys.pop();
    let i = 0;
    for (;;) {
      const [l, r] = [i * 2 + 1, i * 2 + 2];
      let least = i;
      if (l < this.items.length && this.keys[l] < this.keys[least]) least = l;
      if (r < this.items.length && this.keys[r] < this.keys[least]) least = r;
      if (least === i) break;
      this.swap(i, least);
      i = least;
    }
  }

  private swap(a: number, b: number) {
    [this.items[a], this.items[b]] = [this.items[b], this.items[a]];
    [this.keys[a], this.keys[b]] = [this.keys[b], this.keys[a]];
  }
}
