// Where a plane crosses a mesh, for the Cut mode: the loops it draws on the model as
// a cut is placed, before Rust cuts it for real.

import * as THREE from 'three';

/** A run of the section: corners as 3 floats each, closed when it comes back to its start. */
export interface SectionLoop {
  points: Float32Array;
  closed: boolean;
}

/**
 * The section of the triangles in `positions` (9 floats each) with the plane
 * through `point` square to `normal`, in the positions' coordinates. A corner on
 * the plane counts as in front of it, so both triangles along an edge agree on
 * where it crosses.
 */
export function sectionLoops(positions: Float32Array, point: THREE.Vector3, normal: THREE.Vector3): SectionLoop[] {
  const [nx, ny, nz] = [normal.x, normal.y, normal.z];
  const level = nx * point.x + ny * point.y + nz * point.z;
  // Crossings by edge, and the two crossings of each triangle cut through.
  const ids = new Map<string, number>();
  const corners: number[] = [];
  const pairs: number[] = [];
  const d = [0, 0, 0];
  const crossing = (a: number, b: number) => {
    // From the same end whichever way round, so both triangles get the same point.
    let first = a;
    let second = b;
    for (let k = 0; k < 3; k++) {
      if (positions[a + k] !== positions[b + k]) {
        if (positions[a + k] > positions[b + k]) [first, second] = [b, a];
        break;
      }
    }
    const key = `${positions[first]},${positions[first + 1]},${positions[first + 2]},${positions[second]},${positions[second + 1]},${positions[second + 2]}`;
    let id = ids.get(key);
    if (id === undefined) {
      const da = nx * positions[first] + ny * positions[first + 1] + nz * positions[first + 2] - level;
      const db = nx * positions[second] + ny * positions[second + 1] + nz * positions[second + 2] - level;
      const t = da / (da - db);
      for (let k = 0; k < 3; k++) corners.push(positions[first + k] + (positions[second + k] - positions[first + k]) * t);
      id = corners.length / 3 - 1;
      ids.set(key, id);
    }
    return id;
  };
  for (let i = 0; i < positions.length; i += 9) {
    let front = 0;
    for (let c = 0; c < 3; c++) {
      const at = i + c * 3;
      d[c] = nx * positions[at] + ny * positions[at + 1] + nz * positions[at + 2] - level;
      if (d[c] >= 0) front++;
    }
    if (front === 0 || front === 3) continue;
    const ends: number[] = [];
    for (let c = 0; c < 3; c++) {
      const e = (c + 1) % 3;
      if (d[c] >= 0 !== d[e] >= 0) ends.push(crossing(i + c * 3, i + e * 3));
    }
    if (ends[0] !== ends[1]) pairs.push(ends[0], ends[1]);
  }

  const around = new Map<number, number[]>();
  for (let s = 0; s < pairs.length; s += 2) {
    for (const [a, b] of [
      [pairs[s], pairs[s + 1]],
      [pairs[s + 1], pairs[s]],
    ]) {
      const list = around.get(a);
      if (list) list.push(b);
      else around.set(a, [b]);
    }
  }
  const used = new Set<string>();
  const edge = (a: number, b: number) => (a < b ? `${a}-${b}` : `${b}-${a}`);
  const loops: SectionLoop[] = [];
  for (let s = 0; s < pairs.length; s += 2) {
    if (used.has(edge(pairs[s], pairs[s + 1]))) continue;
    const start = pairs[s];
    const chain = [start];
    let previous = start;
    let here = pairs[s + 1];
    used.add(edge(start, here));
    let closed = false;
    while (true) {
      chain.push(here);
      const next = (around.get(here) ?? []).find((v) => v !== previous && !used.has(edge(here, v)));
      if (next === undefined) {
        closed = (around.get(here) ?? []).includes(start) && chain.length > 2;
        break;
      }
      used.add(edge(here, next));
      if (next === start) {
        closed = true;
        break;
      }
      previous = here;
      here = next;
    }
    const points = new Float32Array(chain.length * 3);
    chain.forEach((v, i) => points.set(corners.slice(v * 3, v * 3 + 3), i * 3));
    loops.push({ points, closed });
  }
  return loops;
}
