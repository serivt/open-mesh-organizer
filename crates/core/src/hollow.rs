//! Hollowing preview: the inner wall a model would get if it were hollowed with
//! walls of a given thickness, like a resin slicer's "inner" mode. The model itself
//! is never changed; the viewer draws this wall inside it.
//!
//! How: distances to the surface are measured on a voxel grid, in a band just deep
//! enough to reach the wall. What is outside is found by flooding the grid from its
//! border, with the voxels touching the surface as the dam, so the result does not
//! depend on the winding of the triangles (often inconsistent in STL files) and
//! overlapping shells merge. The wall is the surface at the chosen depth inside,
//! traced with marching tetrahedra. The cavity may come out in several separate,
//! closed pockets; each one traps resin and is reported on its own.

use rayon::prelude::*;

use crate::mesh::{Mesh, Triangle, TriangleSource, Vec3};

/// Most grid points used; finer walls on large models get a coarser grid.
const MAX_POINTS: f64 = 16_000_000.0;
/// Grid spacing per wall thickness: enough points across the wall to trace it.
const POINTS_PER_WALL: f32 = 3.0;
/// Empty grid layers around the model, so the outside flood reaches all around.
const PAD: usize = 2;
/// Grid layers per parallel task when measuring distances.
const SLAB: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Hollow {
    /// The inner wall, in the file's coordinates; its triangles face the cavity.
    /// Ordered by cavity, as listed in `cavities`.
    pub inner: Mesh,
    /// Volume of the solid model, in mm³ (estimated from the grid).
    pub volume: f64,
    /// Volume of all the cavities, in mm³.
    pub cavity: f64,
    /// Separate closed cavities, largest first.
    pub cavities: Vec<Cavity>,
}

/// One closed pocket inside the hollowed model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cavity {
    /// In mm³.
    pub volume: f64,
    /// Its triangles in `Hollow::inner`, following those of the cavities before it.
    pub triangles: usize,
}

/// Hollows `src`, scaled per axis by `scale`, with walls `wall` mm thick. The
/// thickness applies to the scaled model, as it would be printed.
pub fn hollow(src: &dyn TriangleSource, wall: f32, scale: Vec3) -> Hollow {
    let mut tris: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(t.map(|v| [v[0] * scale[0], v[1] * scale[1], v[2] * scale[2]])));
    let empty = Hollow {
        inner: Mesh::default(),
        volume: 0.0,
        cavity: 0.0,
        cavities: Vec::new(),
    };
    if tris.is_empty() || wall.is_nan() || wall <= 0.0 {
        return empty;
    }

    let grid = Grid::around(&tris, wall);
    let dist = distances(&tris, &grid, wall + 2.0 * grid.step);
    let outside = flood_outside(&dist, &grid);

    // Positive inside the cavity, negative in the wall and outside.
    let field: Vec<f32> = dist
        .iter()
        .zip(&outside)
        .map(|(&d, &out)| if out || d < dam(&grid) { -1.0 } else { d - wall })
        .collect();

    let cells = grid.step as f64 * grid.step as f64 * grid.step as f64;
    let solid = outside
        .iter()
        .zip(&dist)
        .filter(|&(&out, &d)| !out && d >= dam(&grid))
        .count();
    let surface = outside
        .iter()
        .zip(&dist)
        .filter(|&(&out, &d)| !out && d < dam(&grid))
        .count();
    // About half of the voxels on the surface lie inside it.
    let volume = (solid as f64 + surface as f64 / 2.0) * cells;

    let (labels, count) = label_cavities(&field, &grid);
    // Pockets of a few voxels are noise of the grid, not cavities.
    let smallest = 8.0 * cells;
    let mut pockets: Vec<(f64, Vec<f32>)> = trace(&field, &labels, count, &grid)
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(|p| (enclosed_volume(&p), p))
        .filter(|(volume, _)| *volume >= smallest)
        .collect();
    pockets.sort_by(|a, b| b.0.total_cmp(&a.0));

    let cavities: Vec<Cavity> = pockets
        .iter()
        .map(|(volume, p)| Cavity {
            volume: *volume,
            triangles: p.len() / 9,
        })
        .collect();
    let mut inner = Mesh {
        positions: pockets.into_iter().flat_map(|(_, p)| p).collect(),
    };
    for v in inner.positions.as_chunks_mut::<3>().0 {
        for (c, s) in v.iter_mut().zip(scale) {
            *c /= s;
        }
    }
    Hollow {
        inner,
        volume,
        cavity: cavities.iter().map(|c| c.volume).sum(),
        cavities,
    }
}

/// No cavity at this grid point.
const NONE: u32 = u32::MAX;

/// Steps between grid points that share an edge of the tetrahedra in `TETS`: the
/// axes, the face diagonals and the cube diagonal, both ways. Points joined this
/// way end up on one traced surface, so they belong to one cavity.
const LINKS: [[isize; 3]; 14] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
    [1, 1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, -1],
    [1, 1, 1],
    [-1, -1, -1],
];

/// Numbers the separate cavities: grid points where `field` is positive, joined
/// through `LINKS`. Returns the cavity of each point (or `NONE`) and how many there are.
fn label_cavities(field: &[f32], grid: &Grid) -> (Vec<u32>, usize) {
    let [nx, ny, nz] = grid.n;
    let mut labels = vec![NONE; field.len()];
    let mut count = 0u32;
    let mut stack = Vec::new();
    for start in 0..field.len() {
        if field[start] <= 0.0 || labels[start] != NONE {
            continue;
        }
        labels[start] = count;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let at = [
                (i % nx) as isize,
                ((i / nx) % ny) as isize,
                (i / (nx * ny)) as isize,
            ];
            for step in LINKS {
                let [x, y, z] = [0, 1, 2].map(|a| at[a] + step[a]);
                if x < 0 || y < 0 || z < 0 || x >= nx as isize || y >= ny as isize || z >= nz as isize {
                    continue;
                }
                let j = grid.index(x as usize, y as usize, z as usize);
                if field[j] > 0.0 && labels[j] == NONE {
                    labels[j] = count;
                    stack.push(j);
                }
            }
        }
        count += 1;
    }
    (labels, count as usize)
}

/// Voxels closer to the surface than this form the dam the outside flood cannot
/// cross: every grid edge that crosses the surface has an end within half a step.
fn dam(grid: &Grid) -> f32 {
    grid.step * 0.55
}

struct Grid {
    origin: Vec3,
    step: f32,
    n: [usize; 3],
}

impl Grid {
    fn around(tris: &[Triangle], wall: f32) -> Grid {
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
        let coarsest = (box_volume / MAX_POINTS).cbrt() as f32;
        let step = (wall / POINTS_PER_WALL).max(coarsest).max(0.02);
        let pad = PAD as f32 * step;
        Grid {
            origin: [0, 1, 2].map(|i| min[i] - pad),
            step,
            n: [0, 1, 2].map(|i| (size[i] / step).ceil() as usize + 2 * PAD + 1),
        }
    }

    fn len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }

    fn index(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }

    fn point(&self, x: usize, y: usize, z: usize) -> Vec3 {
        [
            self.origin[0] + x as f32 * self.step,
            self.origin[1] + y as f32 * self.step,
            self.origin[2] + z as f32 * self.step,
        ]
    }

    /// Grid points from `lo` to `hi` (inclusive) along `axis`, clamped to the grid.
    fn span(&self, axis: usize, lo: f32, hi: f32) -> (usize, usize) {
        let to = |c: f32| ((c - self.origin[axis]) / self.step).clamp(0.0, (self.n[axis] - 1) as f32);
        (to(lo).ceil() as usize, to(hi).floor() as usize)
    }
}

/// Distance from each grid point to the surface, up to `band`; farther points get `band`.
fn distances(tris: &[Triangle], grid: &Grid, band: f32) -> Vec<f32> {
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
fn flood_outside(dist: &[f32], grid: &Grid) -> Vec<bool> {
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

/// Cube corners by bit: x = 1, y = 2, z = 4.
const CORNERS: [[usize; 3]; 8] = [
    [0, 0, 0],
    [1, 0, 0],
    [0, 1, 0],
    [1, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [0, 1, 1],
    [1, 1, 1],
];
/// Six tetrahedra around the diagonal from corner 0 to 7. Every cube splits its
/// faces the same way, so the traced surface has no cracks between cubes.
const TETS: [[usize; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 3, 2, 7],
    [0, 2, 6, 7],
    [0, 6, 4, 7],
    [0, 4, 5, 7],
    [0, 5, 1, 7],
];

/// Traces where `field` crosses zero, facing the positive side: the triangle soup
/// of each of the `count` cavities in `labels`.
fn trace(field: &[f32], labels: &[u32], count: usize, grid: &Grid) -> Vec<Vec<f32>> {
    let [nx, ny, nz] = grid.n;
    let layers: Vec<Vec<Vec<f32>>> = (0..nz - 1)
        .into_par_iter()
        .map(|z| {
            let mut out = vec![Vec::new(); count];
            for y in 0..ny - 1 {
                for x in 0..nx - 1 {
                    let corners = CORNERS.map(|[dx, dy, dz]| grid.index(x + dx, y + dy, z + dz));
                    let values = corners.map(|i| field[i]);
                    if values.iter().all(|&v| v > 0.0) || values.iter().all(|&v| v <= 0.0) {
                        continue;
                    }
                    let points = CORNERS.map(|[dx, dy, dz]| grid.point(x + dx, y + dy, z + dz));
                    for tet in TETS {
                        // Positive corners of a tetrahedron are linked, so any of them names its cavity.
                        let Some(&c) = tet.iter().find(|&&c| values[c] > 0.0) else {
                            continue;
                        };
                        let cavity = labels[corners[c]] as usize;
                        tetrahedron(tet.map(|c| (points[c], values[c])), &mut out[cavity]);
                    }
                }
            }
            out
        })
        .collect();
    let mut cavities = vec![Vec::new(); count];
    for layer in layers {
        for (all, part) in cavities.iter_mut().zip(layer) {
            all.extend(part);
        }
    }
    cavities
}

fn tetrahedron(corners: [(Vec3, f32); 4], out: &mut Vec<f32>) {
    let (inside, outside): (Vec<&(Vec3, f32)>, Vec<_>) = corners.iter().partition(|(_, v)| *v > 0.0);
    let cut = |a: &(Vec3, f32), b: &(Vec3, f32)| -> Vec3 {
        let t = a.1 / (a.1 - b.1);
        [0, 1, 2].map(|i| a.0[i] + (b.0[i] - a.0[i]) * t)
    };
    let toward = inside.first().map(|c| c.0);
    let mut emit = |a: Vec3, b: Vec3, c: Vec3| {
        let Some(p) = toward else { return };
        // Face the cavity: the side of the positive corners.
        let n = cross(sub(b, a), sub(c, a));
        let (b, c) = if dot(n, sub(p, a)) < 0.0 { (c, b) } else { (b, c) };
        for v in [a, b, c] {
            out.extend_from_slice(&v);
        }
    };
    match (inside.len(), outside.len()) {
        (1, 3) => emit(
            cut(inside[0], outside[0]),
            cut(inside[0], outside[1]),
            cut(inside[0], outside[2]),
        ),
        (3, 1) => emit(
            cut(outside[0], inside[0]),
            cut(outside[0], inside[1]),
            cut(outside[0], inside[2]),
        ),
        (2, 2) => {
            let a = cut(inside[0], outside[0]);
            let b = cut(inside[0], outside[1]);
            let c = cut(inside[1], outside[1]);
            let d = cut(inside[1], outside[0]);
            emit(a, b, c);
            emit(a, c, d);
        }
        _ => {}
    }
}

/// Volume enclosed by a closed, consistently wound triangle soup.
fn enclosed_volume(positions: &[f32]) -> f64 {
    let signed: f64 = positions
        .as_chunks::<9>()
        .0
        .par_iter()
        .map(|c| {
            let a = [c[0] as f64, c[1] as f64, c[2] as f64];
            let b = [c[3] as f64, c[4] as f64, c[5] as f64];
            let d = [c[6] as f64, c[7] as f64, c[8] as f64];
            (a[0] * (b[1] * d[2] - b[2] * d[1]) - a[1] * (b[0] * d[2] - b[2] * d[0])
                + a[2] * (b[0] * d[1] - b[1] * d[0]))
                / 6.0
        })
        .sum();
    signed.abs()
}

/// Distance from `p` to triangle `t` (Ericson, Real-Time Collision Detection 5.1.5).
fn distance(p: Vec3, t: &Triangle) -> f32 {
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

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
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

    /// Closed box from `min` to `max`, two triangles per face.
    fn cube(min: Vec3, max: Vec3) -> Mesh {
        let corner = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { max[a] } else { min[a] });
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let mut m = Mesh::default();
        for [a, b, c, d] in faces {
            m.push(&[corner(a), corner(b), corner(c)]);
            m.push(&[corner(a), corner(c), corner(d)]);
        }
        m
    }

    fn bounds(m: &Mesh) -> (Vec3, Vec3) {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for v in m.positions.as_chunks::<3>().0 {
            for i in 0..3 {
                min[i] = min[i].min(v[i]);
                max[i] = max[i].max(v[i]);
            }
        }
        (min, max)
    }

    #[test]
    fn cube_gets_an_inner_cube() {
        let h = hollow(&cube([0.0; 3], [20.0; 3]), 2.0, [1.0; 3]);
        let (min, max) = bounds(&h.inner);
        for i in 0..3 {
            assert!((min[i] - 2.0).abs() < 0.4, "min {min:?}");
            assert!((max[i] - 18.0).abs() < 0.4, "max {max:?}");
        }
        assert!(
            (h.cavity - 16.0f64.powi(3)).abs() / 16.0f64.powi(3) < 0.08,
            "cavity {}",
            h.cavity
        );
        assert!((h.volume - 8000.0).abs() / 8000.0 < 0.08, "volume {}", h.volume);
    }

    #[test]
    fn winding_does_not_matter() {
        let mut flipped = cube([0.0; 3], [20.0; 3]);
        // Reverse every other triangle, as broken STL exports do.
        for (i, c) in flipped.positions.as_chunks_mut::<9>().0.iter_mut().enumerate() {
            if i % 2 == 0 {
                c.swap(3, 6);
                c.swap(4, 7);
                c.swap(5, 8);
            }
        }
        let a = hollow(&cube([0.0; 3], [20.0; 3]), 2.0, [1.0; 3]);
        let b = hollow(&flipped, 2.0, [1.0; 3]);
        assert!((a.cavity - b.cavity).abs() < 1e-6);
    }

    #[test]
    fn wall_is_measured_on_the_scaled_model() {
        // Scaled twice as tall, the 2 mm walls are 1 mm in the file along Z.
        let h = hollow(&cube([0.0; 3], [20.0; 3]), 2.0, [1.0, 1.0, 2.0]);
        let (min, max) = bounds(&h.inner);
        assert!(
            (min[2] - 1.0).abs() < 0.3 && (max[2] - 19.0).abs() < 0.3,
            "{min:?} {max:?}"
        );
        assert!((min[0] - 2.0).abs() < 0.4, "{min:?}");
    }

    #[test]
    fn separate_pockets_are_separate_cavities() {
        let mut two = cube([0.0; 3], [20.0; 3]);
        two.positions
            .extend(cube([30.0, 0.0, 0.0], [40.0, 10.0, 10.0]).positions);
        let h = hollow(&two, 2.0, [1.0; 3]);
        assert_eq!(h.cavities.len(), 2);
        // Largest first: 16³ then 6³.
        assert!(
            (h.cavities[0].volume - 4096.0).abs() / 4096.0 < 0.08,
            "{:?}",
            h.cavities
        );
        assert!(
            (h.cavities[1].volume - 216.0).abs() / 216.0 < 0.2,
            "{:?}",
            h.cavities
        );
        let triangles: usize = h.cavities.iter().map(|c| c.triangles).sum();
        assert_eq!(triangles * 9, h.inner.positions.len());
        assert!((h.cavity - h.cavities[0].volume - h.cavities[1].volume).abs() < 1e-6);
    }

    #[test]
    fn one_box_is_one_cavity() {
        let h = hollow(&cube([0.0; 3], [20.0; 3]), 2.0, [1.0; 3]);
        assert_eq!(h.cavities.len(), 1);
        assert_eq!(h.cavities[0].triangles * 9, h.inner.positions.len());
    }

    #[test]
    fn thick_walls_leave_no_cavity() {
        let h = hollow(&cube([0.0; 3], [10.0; 3]), 6.0, [1.0; 3]);
        assert!(h.inner.positions.is_empty());
        assert_eq!(h.cavity, 0.0);
    }

    #[test]
    fn inner_wall_faces_the_cavity() {
        let h = hollow(&cube([0.0; 3], [20.0; 3]), 2.0, [1.0; 3]);
        // Facing inwards, the signed volume of the inner wall is negative.
        let signed: f64 = h
            .inner
            .positions
            .as_chunks::<9>()
            .0
            .iter()
            .map(|c| {
                let [a, b, d] = [[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]];
                dot(a, cross(b, d)) as f64 / 6.0
            })
            .sum();
        assert!(signed < 0.0);
    }

    #[test]
    fn distance_to_triangle() {
        let t = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        assert!((distance([2.0, 2.0, 3.0], &t) - 3.0).abs() < 1e-5);
        assert!((distance([-3.0, -4.0, 0.0], &t) - 5.0).abs() < 1e-5);
        assert!((distance([10.0, 10.0, 0.0], &t) - 50f32.sqrt()).abs() < 1e-4);
    }
}
