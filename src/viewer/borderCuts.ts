// The borders between segment parts as cuts of the Cut mode: each run of edges
// where two parts meet, laid on the plane that fits it best, so the parts found
// can be cut apart for real, with connectors, and saved.

type Triple = [number, number, number];

export interface BorderCut {
  origin: Triple;
  normal: Triple;
  radius: number;
}

/** A border farther than this from flat, as a share of its radius, makes no cut. */
const MAX_BEND = 0.35;
/** Fewer corners than this is a speck, not a border. */
const MIN_CORNERS = 6;

/**
 * Cuts along the borders between the parts in `labels` (one per triangle of
 * `positions`, 9 floats each, in the same coordinates), and how many borders were
 * too bent to lie on a plane.
 */
export function borderCuts(positions: Float32Array, labels: ArrayLike<number>): { cuts: BorderCut[]; bent: number } {
  // Corners welded where they are equal.
  const ids = new Map<string, number>();
  const corners: number[] = [];
  const corner = (at: number) => {
    const key = `${positions[at]},${positions[at + 1]},${positions[at + 2]}`;
    let id = ids.get(key);
    if (id === undefined) {
      id = corners.length / 3;
      ids.set(key, id);
      corners.push(positions[at], positions[at + 1], positions[at + 2]);
    }
    return id;
  };
  const count = Math.min(labels.length, positions.length / 9);
  const welded = new Uint32Array(count * 3);
  for (let t = 0; t < count; t++) for (let c = 0; c < 3; c++) welded[t * 3 + c] = corner(t * 9 + c * 3);
  const n = corners.length / 3;

  // The edges where two parts meet, by the pair of parts.
  const seen = new Map<number, number>();
  const borders = new Map<string, [number, number][]>();
  for (let t = 0; t < count; t++) {
    for (let c = 0; c < 3; c++) {
      const a = welded[t * 3 + c];
      const b = welded[t * 3 + ((c + 1) % 3)];
      if (a === b) continue;
      const key = Math.min(a, b) * n + Math.max(a, b);
      const other = seen.get(key);
      if (other === undefined) {
        seen.set(key, t);
        continue;
      }
      const [la, lb] = [labels[t], labels[other]];
      if (la === lb) continue;
      const pair = `${Math.min(la, lb)}-${Math.max(la, lb)}`;
      const list = borders.get(pair);
      if (list) list.push([a, b]);
      else borders.set(pair, [[a, b]]);
    }
  }

  const cuts: BorderCut[] = [];
  let bent = 0;
  const root = new Map<number, number>();
  const find = (v: number): number => {
    let r = v;
    while (root.get(r) !== r) r = root.get(r)!;
    root.set(v, r);
    return r;
  };
  for (const edges of borders.values()) {
    // Each place the two parts touch apart.
    root.clear();
    for (const [a, b] of edges) {
      if (!root.has(a)) root.set(a, a);
      if (!root.has(b)) root.set(b, b);
      root.set(find(a), find(b));
    }
    const runs = new Map<number, number[]>();
    for (const v of root.keys()) {
      const r = find(v);
      const run = runs.get(r);
      if (run) run.push(v);
      else runs.set(r, [v]);
    }
    for (const run of runs.values()) {
      if (run.length < MIN_CORNERS) continue;
      const cut = planeOf(run.map((v) => [corners[v * 3], corners[v * 3 + 1], corners[v * 3 + 2]]));
      if (cut) cuts.push(cut);
      else bent++;
    }
  }
  return { cuts, bent };
}

/** The plane that fits the points best (least squares), or null if they bend too far from it. */
function planeOf(points: Triple[]): BorderCut | null {
  const centre: Triple = [0, 0, 0];
  for (const p of points) for (let k = 0; k < 3; k++) centre[k] += p[k] / points.length;
  const m = [
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
  ];
  for (const p of points) {
    const d = [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]];
    for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) m[i][j] += d[i] * d[j];
  }
  const normal = leastAxis(m);
  let reach = 0;
  let off = 0;
  for (const p of points) {
    const d = [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]];
    reach = Math.max(reach, Math.hypot(d[0], d[1], d[2]));
    off = Math.max(off, Math.abs(d[0] * normal[0] + d[1] * normal[1] + d[2] * normal[2]));
  }
  if (!(reach > 0) || off > MAX_BEND * reach) return null;
  return { origin: centre, normal, radius: Math.round((reach * 1.08 + 0.5) * 10) / 10 };
}

/** The eigenvector of the symmetric 3×3 matrix with the least eigenvalue (Jacobi rotations). */
function leastAxis(a: number[][]): Triple {
  const v = [
    [1, 0, 0],
    [0, 1, 0],
    [0, 0, 1],
  ];
  for (let sweep = 0; sweep < 32; sweep++) {
    const off = Math.abs(a[0][1]) + Math.abs(a[0][2]) + Math.abs(a[1][2]);
    if (off < 1e-12 * (Math.abs(a[0][0]) + Math.abs(a[1][1]) + Math.abs(a[2][2]) + 1e-30)) break;
    for (const [p, q] of [
      [0, 1],
      [0, 2],
      [1, 2],
    ]) {
      if (a[p][q] === 0) continue;
      const theta = (a[q][q] - a[p][p]) / (2 * a[p][q]);
      const t = Math.sign(theta || 1) / (Math.abs(theta) + Math.sqrt(theta * theta + 1));
      const c = 1 / Math.sqrt(t * t + 1);
      const s = t * c;
      for (let k = 0; k < 3; k++) {
        const [akp, akq] = [a[k][p], a[k][q]];
        a[k][p] = c * akp - s * akq;
        a[k][q] = s * akp + c * akq;
      }
      for (let k = 0; k < 3; k++) {
        const [apk, aqk] = [a[p][k], a[q][k]];
        a[p][k] = c * apk - s * aqk;
        a[q][k] = s * apk + c * aqk;
      }
      for (let k = 0; k < 3; k++) {
        const [vkp, vkq] = [v[k][p], v[k][q]];
        v[k][p] = c * vkp - s * vkq;
        v[k][q] = s * vkp + c * vkq;
      }
    }
  }
  let least = 0;
  for (let i = 1; i < 3; i++) if (a[i][i] < a[least][least]) least = i;
  const axis: Triple = [v[0][least], v[1][least], v[2][least]];
  const l = Math.hypot(...axis) || 1;
  return axis.map((x) => x / l) as Triple;
}
