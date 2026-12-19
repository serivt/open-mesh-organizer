//! Voxel grid shared by the hollowing and segmentation previews: distances from
//! grid points to a triangle soup, and which points lie outside it, found by
//! flooding from the border so the winding of the triangles does not matter.

use rayon::prelude::*;

use crate::mesh::{Triangle, Vec3};

/// Empty grid layers around the model, so the outside flood reaches all around.
const PAD: usize = 2;
/// Grid layers per parallel task when measuring distances.
const SLAB: usize = 4;

/// Voxels closer to the surface than this form the dam the outside flood cannot
/// cross: every grid edge that crosses the surface has an end within half a step.
pub(crate) fn dam(grid: &Grid) -> f32 {
    grid.step * 0.55
}

pub(crate) struct Grid {
    pub origin: Vec3,
    /// Spacing of the grid points, in mm.
    pub step: f32,
    /// Points along each axis.
    pub n: [usize; 3],
}

impl Grid {
    /// A grid around `tris` with points `finest` mm apart, or wider if that would
    /// take more than `max_points`.
    pub fn around(tris: &[Triangle], finest: f32, max_points: f64) -> Grid {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for v in tris.iter().flatten() {
            for i in 0..3 {
                min[i] = min[i].min(v[i]);
                max[i] = max[i].max(v[i]);
            }
        }
        let size = [0, 1, 2].map(|i| (max[i] - min[i]).max(1e-3));
        let box_volume = size.iter().map(|&s| s as f64).product::<f64>();
        let coarsest = (box_volume / max_points).cbrt() as f32;
        let step = finest.max(coarsest).max(0.02);
        let pad = PAD as f32 * step;
        Grid {
            origin: [0, 1, 2].map(|i| min[i] - pad),
            step,
            n: [0, 1, 2].map(|i| (size[i] / step).ceil() as usize + 2 * PAD + 1),
        }
    }

    pub fn len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }

    pub fn index(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }

    pub fn point(&self, x: usize, y: usize, z: usize) -> Vec3 {
        [
            self.origin[0] + x as f32 * self.step,
            self.origin[1] + y as f32 * self.step,
            self.origin[2] + z as f32 * self.step,
        ]
    }

    /// Grid points from `lo` to `hi` (inclusive) along `axis`, clamped to the grid.
    pub fn span(&self, axis: usize, lo: f32, hi: f32) -> (usize, usize) {
        let to = |c: f32| ((c - self.origin[axis]) / self.step).clamp(0.0, (self.n[axis] - 1) as f32);
        (to(lo).ceil() as usize, to(hi).floor() as usize)
    }
}

/// Distance from each grid point to the surface, up to `band`; farther points get `band`.
pub(crate) fn distances(tris: &[Triangle], grid: &Grid, band: f32) -> Vec<f32> {
    let [nx, ny, nz] = grid.n;
    let slabs = nz.div_ceil(SLAB);
    // Triangles by the slabs their band reaches, so each slab is measured on its own.
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); slabs];
    for (i, t) in tris.iter().enumerate() {
        let lo = t.iter().map(|v| v[2]).fold(f32::INFINITY, f32::min) - band;
        let hi = t.iter().map(|v| v[2]).fold(f32::NEG_INFINITY, f32::max) + band;
        let (z0, z1) = grid.span(2, lo, hi);
        if z0 > z1 {
            continue;
        }
        for bucket in &mut buckets[z0 / SLAB..=z1 / SLAB] {
            bucket.push(i as u32);
        }
    }

    let mut dist = vec![band; grid.len()];
    dist.par_chunks_mut(nx * ny * SLAB)
        .zip(&buckets)
        .enumerate()
        .for_each(|(s, (chunk, bucket))| {
            let first = s * SLAB;
            let layers = chunk.len() / (nx * ny);
            for &i in bucket {
                let t = &tris[i as usize];
                let lo = [0, 1, 2].map(|a| t.iter().map(|v| v[a]).fold(f32::INFINITY, f32::min) - band);
                let hi = [0, 1, 2].map(|a| t.iter().map(|v| v[a]).fold(f32::NEG_INFINITY, f32::max) + band);
                let (x0, x1) = grid.span(0, lo[0], hi[0]);
                let (y0, y1) = grid.span(1, lo[1], hi[1]);
                let (z0, z1) = grid.span(2, lo[2], hi[2]);
                let z0 = z0.max(first);
                let z1 = z1.min(first + layers - 1);
                for z in z0..=z1 {
                    for y in y0..=y1 {
                        let row = ((z - first) * ny + y) * nx;
                        for x in x0..=x1 {
                            let d = distance(grid.point(x, y, z), t);
                            let slot = &mut chunk[row + x];
                            if d < *slot {
                                *slot = d;
                            }
                        }
                    }
                }
            }
        });
    dist
}

/// Marks the grid points reachable from the border without crossing the surface.
pub(crate) fn flood_outside(dist: &[f32], grid: &Grid) -> Vec<bool> {
    let [nx, ny, nz] = grid.n;
    let dam = dam(grid);
    let mut outside = vec![false; grid.len()];
    let mut stack: Vec<usize> = Vec::new();
    let visit = |i: usize, outside: &mut Vec<bool>, stack: &mut Vec<usize>| {
        if !outside[i] && dist[i] >= dam {
            outside[i] = true;
            stack.push(i);
        }
    };
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                if x == 0 || y == 0 || z == 0 || x == nx - 1 || y == ny - 1 || z == nz - 1 {
                    visit(grid.index(x, y, z), &mut outside, &mut stack);
                }
            }
        }
    }
    while let Some(i) = stack.pop() {
        let x = i % nx;
        let y = (i / nx) % ny;
        let z = i / (nx * ny);
        if x > 0 {
            visit(i - 1, &mut outside, &mut stack);
        }
        if x + 1 < nx {
            visit(i + 1, &mut outside, &mut stack);
        }
        if y > 0 {
            visit(i - nx, &mut outside, &mut stack);
        }
        if y + 1 < ny {
            visit(i + nx, &mut outside, &mut stack);
        }
        if z > 0 {
            visit(i - nx * ny, &mut outside, &mut stack);
        }
        if z + 1 < nz {
            visit(i + nx * ny, &mut outside, &mut stack);
        }
    }
    outside
}

/// Distance from `p` to triangle `t` (Ericson, Real-Time Collision Detection 5.1.5).
pub(crate) fn distance(p: Vec3, t: &Triangle) -> f32 {
    let [a, b, c] = *t;
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return len(ap);
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return len(bp);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return len(sub(ap, scale(ab, v)));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return len(cp);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return len(sub(ap, scale(ac, w)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return len(sub(bp, scale(sub(c, b), w)));
    }
    let denom = va + vb + vc;
    if denom == 0.0 {
        // Degenerate triangle: its edges were covered above.
        return len(ap);
    }
    let v = vb / denom;
    let w = vc / denom;
    len(sub(
        ap,
        [
            ab[0] * v + ac[0] * w,
            ab[1] * v + ac[1] * w,
            ab[2] * v + ac[2] * w,
        ],
    ))
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn len(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_to_triangle() {
        let t = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        assert!((distance([2.0, 2.0, 3.0], &t) - 3.0).abs() < 1e-5);
        assert!((distance([-3.0, -4.0, 0.0], &t) - 5.0).abs() < 1e-5);
        assert!((distance([10.0, 10.0, 0.0], &t) - 50f32.sqrt()).abs() < 1e-4);
    }
}
