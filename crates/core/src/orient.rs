//! How well a model would print (resin, layer by layer up from the plate) with each
//! of its sides facing the plate, for the Orient action. For every orientation it
//! measures what resin printing guides warn about:
//!
//! - overhangs: area facing the plate at less than about 45° from flat, which needs
//!   supports (weighted from 60° down to 30° from flat);
//! - islands: points lower than everything around them, which start printing in mid
//!   resin; found as the minima of height over the surface that stand out by more
//!   than a grid cell (persistence, from a union-find sweep up the heights);
//! - suction cups: hollows opening towards the plate, which seal and pull on each
//!   peel; found as the liquid the surface would hold with gravity turned upwards (a
//!   minimax flood, as for pools in cavities), in mm³;
//! - flat areas facing the plate, printed as one large layer that peels hard;
//! - height, in layers to print.
//!
//! The work is done on the model reduced to a grid (corners clustered into cells
//! about a 128th of its size across), so hundreds of orientations take a second.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use rayon::prelude::*;

use crate::mesh::{Triangle, TriangleSource, Vec3};

/// What printing with one side down would face.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Parts {
    /// Share of the surface that needs supports, 0 to 1.
    pub overhang: f64,
    pub islands: usize,
    /// Liquid held in hollows opening towards the plate, in mm³.
    pub cups: f64,
    /// Share of the surface lying flat towards the plate, 0 to 1.
    pub flat: f64,
    /// Height above the plate, in mm.
    pub height: f64,
}

/// Cells across the model's largest side for the reduced model.
const CELLS: f64 = 128.0;
/// Faces whose normal is further than this from straight down (cosine) need no support.
const OVERHANG_FROM: f64 = 0.5;
/// ...and from this one on they need it fully.
const OVERHANG_FULL: f64 = 0.866;
/// Faces this close to straight down (cosine) lie flat towards the plate.
const FLAT: f64 = 0.98;
/// Hollows holding less than this depth (in cells) are not cups.
const CUP_DEPTH: f64 = 0.5;

/// The model reduced to a grid: clustered corners and the faces between them.
struct Coarse {
    points: Vec<[f64; 3]>,
    faces: Vec<[u32; 3]>,
    /// Neighbours of each point, packed: `next[start[v]..start[v + 1]]`.
    start: Vec<u32>,
    next: Vec<u32>,
    /// The connected piece of surface each point is on.
    piece: Vec<u32>,
    pieces: usize,
    cell: f64,
    /// The cluster of each corner of the original triangles.
    corner: Vec<u32>,
}

impl Coarse {
    fn of(tris: &[Triangle]) -> Coarse {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for v in tris.iter().flatten() {
            for a in 0..3 {
                lo[a] = lo[a].min(v[a] as f64);
                hi[a] = hi[a].max(v[a] as f64);
            }
        }
        let size = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max).max(1e-6);
        let cell = size / CELLS;
        let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
        let mut sums: Vec<([f64; 3], u32)> = Vec::new();
        let mut corner = Vec::with_capacity(tris.len() * 3);
        for v in tris.iter().flatten() {
            let key = [0, 1, 2].map(|a| ((v[a] as f64 - lo[a]) / cell).floor() as i64);
            let id = *ids.entry(key).or_insert_with(|| {
                sums.push(([0.0; 3], 0));
                sums.len() as u32 - 1
            });
            let s = &mut sums[id as usize];
            for a in 0..3 {
                s.0[a] += v[a] as f64;
            }
            s.1 += 1;
            corner.push(id);
        }
        let points: Vec<[f64; 3]> = sums.iter().map(|(s, n)| s.map(|c| c / *n as f64)).collect();
        let faces: Vec<[u32; 3]> = corner
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .filter(|f| f[0] != f[1] && f[1] != f[2] && f[0] != f[2])
            .collect();
        let n = points.len();
        let mut degree = vec![0u32; n + 1];
        for f in &faces {
            for &v in f {
                degree[v as usize + 1] += 2;
            }
        }
        for v in 0..n {
            degree[v + 1] += degree[v];
        }
        let mut fill = degree.clone();
        let mut next = vec![0u32; degree[n] as usize];
        for f in &faces {
            for k in 0..3 {
                let v = f[k] as usize;
                next[fill[v] as usize] = f[(k + 1) % 3];
                next[fill[v] as usize + 1] = f[(k + 2) % 3];
                fill[v] += 2;
            }
        }
        // Pieces of surface, by walking the neighbours.
        let mut piece = vec![u32::MAX; n];
        let mut pieces = 0;
        for s in 0..n {
            if piece[s] != u32::MAX {
                continue;
            }
            piece[s] = pieces;
            let mut stack = vec![s];
            while let Some(v) = stack.pop() {
                for &u in &next[degree[v] as usize..degree[v + 1] as usize] {
                    if piece[u as usize] == u32::MAX {
                        piece[u as usize] = pieces;
                        stack.push(u as usize);
                    }
                }
            }
            pieces += 1;
        }
        Coarse {
            points,
            faces,
            start: degree,
            next,
            piece,
            pieces: pieces as usize,
            cell,
            corner,
        }
    }

    fn around(&self, v: usize) -> &[u32] {
        &self.next[self.start[v] as usize..self.start[v + 1] as usize]
    }
}

/// `count` directions spread evenly over the sphere (a Fibonacci lattice).
pub fn directions(count: usize) -> Vec<[f64; 3]> {
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..count)
        .map(|i| {
            let z = 1.0 - 2.0 * (i as f64 + 0.5) / count as f64;
            let r = (1.0 - z * z).sqrt();
            let a = golden * i as f64;
            [r * a.cos(), r * a.sin(), z]
        })
        .collect()
}

fn scaled(src: &dyn TriangleSource, scale: Vec3) -> Vec<Triangle> {
    let mut tris = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(t.map(|v| [0, 1, 2].map(|a| v[a] * scale[a]))));
    tris
}

/// What printing would face with each of `count` directions of the model (scaled by
/// `scale`) pointing down at the plate: the directions and their parts.
pub fn survey(src: &dyn TriangleSource, scale: Vec3, count: usize) -> Vec<([f64; 3], Parts)> {
    let tris = scaled(src, scale);
    if tris.is_empty() {
        return Vec::new();
    }
    let coarse = Coarse::of(&tris);
    directions(count)
        .into_par_iter()
        .map(|down| (down, measure(&coarse, down).0))
        .collect()
}

/// What printing with `down` (in the scaled model's frame) facing the plate would
/// face, and how each triangle of the model fares: a byte per triangle, 0 to 200 how
/// much it needs supports, `ISLAND` near an island, `CUP` inside a suction cup.
pub fn map(src: &dyn TriangleSource, scale: Vec3, down: [f64; 3]) -> (Parts, Vec<u8>) {
    let tris = scaled(src, scale);
    if tris.is_empty() {
        return (Parts::default(), Vec::new());
    }
    let down = normalize(down);
    let coarse = Coarse::of(&tris);
    let (parts, islands, cups) = measure(&coarse, down);
    // Islands are a point: the cells around them show where.
    let mut near_island = vec![false; coarse.points.len()];
    for &v in &islands {
        let mut ring = vec![v];
        for _ in 0..2 {
            let mut grown = ring.clone();
            for &w in &ring {
                grown.extend(coarse.around(w as usize));
            }
            ring = grown;
        }
        for w in ring {
            near_island[w as usize] = true;
        }
    }
    let marks = tris
        .iter()
        .enumerate()
        .map(|(t, tri)| {
            let c = &coarse.corner[t * 3..t * 3 + 3];
            if c.iter().any(|&v| near_island[v as usize]) {
                ISLAND
            } else if c.iter().all(|&v| cups[v as usize]) {
                CUP
            } else {
                let n = unit_normal(tri);
                (support(dot(n, down)) * 200.0).round() as u8
            }
        })
        .collect();
    (parts, marks)
}

/// Marks of `map` for triangles by an island and in a suction cup.
pub const ISLAND: u8 = 250;
pub const CUP: u8 = 251;

/// How much a face facing `facing` (cosine of its normal to straight down) needs supports.
fn support(facing: f64) -> f64 {
    ((facing - OVERHANG_FROM) / (OVERHANG_FULL - OVERHANG_FROM)).clamp(0.0, 1.0)
}

/// The parts for one direction down, the island points and which points are in cups.
fn measure(coarse: &Coarse, down: [f64; 3]) -> (Parts, Vec<u32>, Vec<bool>) {
    let n = coarse.points.len();
    let height: Vec<f64> = coarse.points.iter().map(|p| -dot(*p, down)).collect();
    let (lo, hi) = height
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)));

    let mut total = 0.0;
    let mut overhang = 0.0;
    let mut flat = 0.0;
    // Each point's share of the area seen along the up axis, positive where the
    // surface faces the plate.
    let mut share = vec![0.0f64; n];
    for f in &coarse.faces {
        let [a, b, c] = f.map(|v| coarse.points[v as usize]);
        let cross = cross(sub(b, a), sub(c, a));
        let area = dot(cross, cross).sqrt() / 2.0;
        if area == 0.0 {
            continue;
        }
        let facing = dot(cross, down) / (2.0 * area);
        total += area;
        overhang += area * support(facing);
        if facing > FLAT {
            flat += area;
        }
        for &v in f {
            share[v as usize] += dot(cross, down) / 6.0;
        }
    }

    let islands = islands(coarse, &height);
    let (cups, in_cup) = cups(coarse, &height, &share);
    let total = total.max(1e-12);
    let parts = Parts {
        overhang: overhang / total,
        islands: islands.len(),
        cups,
        flat: flat / total,
        height: hi - lo,
    };
    (parts, islands, in_cup)
}

/// The points where printing starts in mid resin: minima of height that stand out
/// by more than a cell, and the lowest point of each piece. A sweep up the heights
/// grows regions from each minimum; when two meet, the higher one dies, and it was
/// an island if it had grown more than a cell deep.
fn islands(coarse: &Coarse, height: &[f64]) -> Vec<u32> {
    let n = height.len();
    let mut order: Vec<u32> = (0..n as u32).collect();
    order.sort_unstable_by(|&a, &b| height[a as usize].total_cmp(&height[b as usize]));
    let mut parent: Vec<u32> = (0..n as u32).collect();
    // The lowest point of each region, kept at its root: the region with the lower
    // bottom keeps its root when two meet.
    let lowest: Vec<u32> = (0..n as u32).collect();
    let mut active = vec![false; n];
    let mut found = Vec::new();
    fn root(parent: &mut [u32], mut v: u32) -> u32 {
        while parent[v as usize] != v {
            parent[v as usize] = parent[parent[v as usize] as usize];
            v = parent[v as usize];
        }
        v
    }
    for &v in &order {
        active[v as usize] = true;
        let mut mine = v;
        for &u in coarse.around(v as usize) {
            if !active[u as usize] {
                continue;
            }
            let (a, b) = (root(&mut parent, mine), root(&mut parent, u));
            if a == b {
                continue;
            }
            let (la, lb) = (lowest[a as usize], lowest[b as usize]);
            // The region with the higher bottom ends here.
            let (keep, gone) = if height[la as usize] <= height[lb as usize] {
                (a, b)
            } else {
                (b, a)
            };
            let bottom = lowest[gone as usize];
            if height[v as usize] - height[bottom as usize] > coarse.cell {
                found.push(bottom);
            }
            parent[gone as usize] = keep;
            mine = keep;
        }
    }
    // What is left: the bottom of each piece, the first thing printed of it.
    let mut seen = vec![false; coarse.pieces];
    for v in 0..n as u32 {
        let r = root(&mut parent, v);
        let piece = coarse.piece[r as usize] as usize;
        if !seen[piece] && r == v {
            seen[piece] = true;
            found.push(lowest[r as usize]);
        }
    }
    found
}

/// Liquid the surface would hold with gravity pointing away from the plate, in mm³,
/// and the points under it: hollows that open towards the plate. Flooded from the
/// point of each piece furthest from the plate, the lowest level any path from a
/// point climbs to (against that gravity) is where the liquid stands there.
fn cups(coarse: &Coarse, height: &[f64], share: &[f64]) -> (f64, Vec<bool>) {
    let n = height.len();
    // Against the plate is down for the liquid.
    let depth_of = |v: usize| -height[v];
    let mut level = vec![f64::INFINITY; n];
    let mut heap: BinaryHeap<Reverse<(Ordered, u32)>> = BinaryHeap::new();
    let mut drain = vec![u32::MAX; coarse.pieces];
    for (v, &p) in coarse.piece.iter().enumerate() {
        let p = p as usize;
        if drain[p] == u32::MAX || depth_of(v) < depth_of(drain[p] as usize) {
            drain[p] = v as u32;
        }
    }
    for &v in &drain {
        if v != u32::MAX {
            level[v as usize] = depth_of(v as usize);
            heap.push(Reverse((Ordered(level[v as usize]), v)));
        }
    }
    while let Some(Reverse((Ordered(l), v))) = heap.pop() {
        if l > level[v as usize] {
            continue;
        }
        for &u in coarse.around(v as usize) {
            let w = l.max(depth_of(u as usize));
            if w < level[u as usize] {
                level[u as usize] = w;
                heap.push(Reverse((Ordered(w), u)));
            }
        }
    }
    // Per piece, so the inside of a cavity (facing the other way) cannot take away.
    let mut volume = vec![0.0f64; coarse.pieces];
    let mut wet = vec![false; n];
    for v in 0..n {
        let d = level[v] - depth_of(v);
        if d > 0.0 {
            volume[coarse.piece[v] as usize] += share[v] * d;
            wet[v] = d > CUP_DEPTH * coarse.cell;
        }
    }
    let cupped: Vec<bool> = volume.iter().map(|&v| v > 0.0).collect();
    for v in 0..n {
        wet[v] &= cupped[coarse.piece[v] as usize];
    }
    (volume.iter().map(|v| v.max(0.0)).sum(), wet)
}

/// A level the heap can order.
#[derive(Clone, Copy)]
struct Ordered(f64);

impl PartialEq for Ordered {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0).is_eq()
    }
}

impl Eq for Ordered {}

impl PartialOrd for Ordered {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ordered {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

fn unit_normal(t: &Triangle) -> [f64; 3] {
    let [a, b, c] = t.map(|v| v.map(f64::from));
    normalize(cross(sub(b, a), sub(c, a)))
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    if l == 0.0 { a } else { a.map(|c| c / l) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    /// A closed box, facing out, split fine enough for the grid.
    fn cuboid(size: [f32; 3]) -> Mesh {
        let mut mesh = Mesh::default();
        let p = |x: bool, y: bool, z: bool| [x, y, z].map(|b| b as u8 as f32).map(|c| c);
        let quads = [
            [
                p(false, false, false),
                p(false, true, false),
                p(true, true, false),
                p(true, false, false),
            ],
            [
                p(false, false, true),
                p(true, false, true),
                p(true, true, true),
                p(false, true, true),
            ],
            [
                p(false, false, false),
                p(true, false, false),
                p(true, false, true),
                p(false, false, true),
            ],
            [
                p(false, true, false),
                p(false, true, true),
                p(true, true, true),
                p(true, true, false),
            ],
            [
                p(false, false, false),
                p(false, false, true),
                p(false, true, true),
                p(false, true, false),
            ],
            [
                p(true, false, false),
                p(true, true, false),
                p(true, true, true),
                p(true, false, true),
            ],
        ];
        let n = 20;
        for [a, b, c, d] in quads {
            for i in 0..n {
                for j in 0..n {
                    let at = |u: usize, v: usize| {
                        let (u, v) = (u as f32 / n as f32, v as f32 / n as f32);
                        [0, 1, 2].map(|k| {
                            (a[k]
                                + (b[k] - a[k]) * u
                                + (d[k] - a[k]) * v
                                + (a[k] - b[k] + c[k] - d[k]) * u * v)
                                * size[k]
                        })
                    };
                    mesh.push(&[at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                    mesh.push(&[at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
        mesh
    }

    #[test]
    fn a_slab_on_its_face_is_flat_and_low() {
        let slab = cuboid([40.0, 40.0, 4.0]);
        let (flat_down, _) = map(&slab, [1.0; 3], [0.0, 0.0, -1.0]);
        let (edge_down, _) = map(&slab, [1.0; 3], [1.0, 0.0, 0.0]);
        // On its face: a sixth or so of the area lies flat on the plate, 4 mm high.
        assert!(flat_down.flat > 0.4 && flat_down.height < 4.1, "{flat_down:?}");
        assert!(edge_down.flat < 0.1 && edge_down.height > 39.0, "{edge_down:?}");
        // Tilted on a corner, nothing lies flat and less needs supports than on a face.
        let (corner_down, _) = map(&slab, [1.0; 3], [1.0, 1.0, -1.0]);
        assert_eq!(corner_down.flat, 0.0);
        assert!(
            corner_down.overhang < flat_down.overhang,
            "{corner_down:?} {flat_down:?}"
        );
        assert_eq!(corner_down.islands, 1);
    }

    /// The surface of filled cells of a grid, `size` mm each, facing out.
    fn voxels(filled: impl Fn(i32, i32, i32) -> bool, n: i32, size: f32) -> Mesh {
        let mut mesh = Mesh::default();
        let at = |x: i32, y: i32, z: i32| [x, y, z].map(|c| c as f32 * size);
        for x in 0..n {
            for y in 0..n {
                for z in 0..n {
                    if !filled(x, y, z) {
                        continue;
                    }
                    for (axis, step) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
                        let mut o = [x, y, z];
                        o[axis] += step;
                        if (0..n).contains(&o[0])
                            && (0..n).contains(&o[1])
                            && (0..n).contains(&o[2])
                            && filled(o[0], o[1], o[2])
                        {
                            continue;
                        }
                        // The face's corners, counter-clockwise seen from outside.
                        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                        let mut base = [x, y, z];
                        if step > 0 {
                            base[axis] += 1;
                        }
                        let corner = |du: i32, dv: i32| {
                            let mut c = base;
                            c[u] += du;
                            c[v] += dv;
                            at(c[0], c[1], c[2])
                        };
                        let (a, b, c, d) = (corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1));
                        if step > 0 {
                            mesh.push(&[a, b, c]);
                            mesh.push(&[a, c, d]);
                        } else {
                            mesh.push(&[a, c, b]);
                            mesh.push(&[a, d, c]);
                        }
                    }
                }
            }
        }
        mesh
    }

    #[test]
    fn a_cup_traps_liquid_only_when_open_towards_the_plate() {
        // Walls and floor one cell thick, open at the top (+z).
        let cup = voxels(|x, y, z| x == 0 || y == 0 || x == 9 || y == 9 || z == 0, 10, 2.0);
        let (mouth_down, marks) = map(&cup, [1.0; 3], [0.0, 0.0, 1.0]);
        let (mouth_up, _) = map(&cup, [1.0; 3], [0.0, 0.0, -1.0]);
        // Inside: 16 × 16 × 18 mm.
        assert!(mouth_down.cups > 3000.0, "{mouth_down:?}");
        assert!(mouth_up.cups < 100.0, "{mouth_up:?}");
        assert!(marks.contains(&CUP));
    }

    #[test]
    fn a_survey_covers_the_sphere() {
        let cube = cuboid([10.0, 10.0, 10.0]);
        let all = survey(&cube, [1.0; 3], 64);
        assert_eq!(all.len(), 64);
        assert!(all.iter().all(|(d, _)| (dot(*d, *d) - 1.0).abs() < 1e-9));
    }
}
