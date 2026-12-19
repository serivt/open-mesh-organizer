// Uniform grid over the centres of a mesh's triangles, to find the ones near a point
// fast: the paint brush asks for the triangles under it on every move, and walking
// a million triangles each time would stall the pointer.

export class TriangleGrid {
  private min: [number, number, number];
  private cell: number;
  private n: [number, number, number];
  /** Triangles of cell `c` are `items[start[c]..start[c + 1]]`. */
  private start: Uint32Array;
  private items: Uint32Array;
  private centres: Float32Array;

  /** `positions`: 9 floats (three corners) per triangle. */
  constructor(positions: Float32Array) {
    const count = positions.length / 9;
    this.centres = new Float32Array(count * 3);
    const min: [number, number, number] = [Infinity, Infinity, Infinity];
    const max: [number, number, number] = [-Infinity, -Infinity, -Infinity];
    for (let t = 0; t < count; t++) {
      for (let a = 0; a < 3; a++) {
        const c = (positions[t * 9 + a] + positions[t * 9 + 3 + a] + positions[t * 9 + 6 + a]) / 3;
        this.centres[t * 3 + a] = c;
        if (c < min[a]) min[a] = c;
        if (c > max[a]) max[a] = c;
      }
    }
    this.min = min;
    const size = Math.max(max[0] - min[0], max[1] - min[1], max[2] - min[2], 1e-3);
    // About a hundred cells across the longest side.
    this.cell = size / 100;
    this.n = [0, 1, 2].map((a) => Math.max(1, Math.ceil((max[a] - min[a]) / this.cell) + 1)) as [
      number,
      number,
      number,
    ];
    const cells = this.n[0] * this.n[1] * this.n[2];
    const of = new Uint32Array(count);
    const counts = new Uint32Array(cells + 1);
    for (let t = 0; t < count; t++) {
      const c = this.cellOf(this.centres[t * 3], this.centres[t * 3 + 1], this.centres[t * 3 + 2]);
      of[t] = c;
      counts[c + 1]++;
    }
    for (let c = 0; c < cells; c++) counts[c + 1] += counts[c];
    this.start = counts.slice();
    this.items = new Uint32Array(count);
    const next = counts.slice(0, cells);
    for (let t = 0; t < count; t++) this.items[next[of[t]]++] = t;
  }

  private axis(v: number, a: number): number {
    return Math.min(this.n[a] - 1, Math.max(0, Math.floor((v - this.min[a]) / this.cell)));
  }

  private cellOf(x: number, y: number, z: number): number {
    return (this.axis(z, 2) * this.n[1] + this.axis(y, 1)) * this.n[0] + this.axis(x, 0);
  }

  /**
   * Calls `visit` with each triangle whose centre lies within `radius` of `p`, with
   * distances measured after scaling each axis by `scale` (the model's scale on
   * screen, so the brush keeps its size in mm whatever the scale).
   */
  near(p: [number, number, number], radius: number, scale: [number, number, number], visit: (t: number) => void) {
    const reach = [0, 1, 2].map((a) => radius / scale[a]);
    const lo = [0, 1, 2].map((a) => this.axis(p[a] - reach[a], a));
    const hi = [0, 1, 2].map((a) => this.axis(p[a] + reach[a], a));
    const r2 = radius * radius;
    for (let z = lo[2]; z <= hi[2]; z++) {
      for (let y = lo[1]; y <= hi[1]; y++) {
        for (let x = lo[0]; x <= hi[0]; x++) {
          const c = (z * this.n[1] + y) * this.n[0] + x;
          for (let i = this.start[c]; i < this.start[c + 1]; i++) {
            const t = this.items[i];
            const dx = (this.centres[t * 3] - p[0]) * scale[0];
            const dy = (this.centres[t * 3 + 1] - p[1]) * scale[1];
            const dz = (this.centres[t * 3 + 2] - p[2]) * scale[2];
            if (dx * dx + dy * dy + dz * dz <= r2) visit(t);
          }
        }
      }
    }
  }
}
