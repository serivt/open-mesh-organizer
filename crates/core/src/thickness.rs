//! How thick the model is under each triangle, for the Thickness action: walls too
//! thin for resin break off or never print. From the middle of each triangle, rays
//! go into the model (the side where a ray crosses the surface an odd number of
//! times on its way out, so the winding does not matter) and the wall is the median
//! distance to the surface they meet, a few rays in a narrow cone so one ray
//! grazing an edge does not decide.

use rayon::prelude::*;

use crate::mesh::{TriangleSource, Vec3};

/// Rays around the one straight in, tilted by `CONE` radians.
const AROUND: usize = 4;
const CONE: f64 = 0.35;
/// Triangles per leaf of the tree.
const LEAF: usize = 4;

/// The wall under each triangle of the model (scaled by `scale`), in mm, in the
/// model's order; NaN where no wall was found (an open model, a speck).
pub fn thickness(src: &dyn TriangleSource, scale: Vec3) -> Vec<f32> {
    let mut tris = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(t.map(|v| [0, 1, 2].map(|a| (v[a] * scale[a]) as f64))));
    if tris.is_empty() {
        return Vec::new();
    }
    let tree = Tree::of(&tris);
    // Hits closer than this are the same crossing (an edge shared by two triangles).
    let size = (0..3)
        .map(|a| tree.nodes[0].max[a] - tree.nodes[0].min[a])
        .fold(0.0, f64::max);
    let same = size * 1e-7;
    (0..tris.len())
        .into_par_iter()
        .map(|i| wall(&tree, i, same).map_or(f32::NAN, |w| w as f32))
        .collect()
}

/// The wall under triangle `i`, if any.
fn wall(tree: &Tree, i: usize, same: f64) -> Option<f64> {
    let t = &tree.tris[i];
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let length = dot(n, n).sqrt();
    if length == 0.0 || !length.is_finite() {
        return None;
    }
    let n = scale(n, 1.0 / length);
    let from = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
    // Leaving a closed model, a ray crosses its surface an odd number of times.
    let inward = if tree.crossings(from, n, i, same) % 2 == 1 {
        n
    } else {
        scale(n, -1.0)
    };
    let (u, v) = basis(inward);
    let (c, s) = (CONE.cos(), CONE.sin());
    let mut hits: Vec<f64> = Vec::with_capacity(AROUND + 1);
    hits.extend(tree.first(from, inward, i));
    for k in 0..AROUND {
        let a = k as f64 * std::f64::consts::TAU / AROUND as f64;
        let side = add(scale(u, a.cos()), scale(v, a.sin()));
        let d = add(scale(inward, c), scale(side, s));
        // Measured square to the wall, not along the slanted ray.
        hits.extend(tree.first(from, d, i).map(|t| t * c));
    }
    if hits.is_empty() {
        return None;
    }
    hits.sort_by(f64::total_cmp);
    Some(hits[hits.len() / 2])
}

/// Two directions square to `d` and to each other.
fn basis(d: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let other = if d[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = cross(d, other);
    let u = scale(u, 1.0 / dot(u, u).sqrt());
    (u, cross(d, u))
}

struct Node {
    min: [f64; 3],
    max: [f64; 3],
    /// A leaf's first triangle in `order`, or an inner node's second child (the first
    /// follows it).
    at: u32,
    /// Triangles in a leaf; 0 for an inner node.
    count: u32,
}

/// Bounding volume hierarchy over the triangles.
pub(crate) struct Tree<'a> {
    tris: &'a [[[f64; 3]; 3]],
    nodes: Vec<Node>,
    order: Vec<u32>,
}

impl<'a> Tree<'a> {
    pub(crate) fn of(tris: &'a [[[f64; 3]; 3]]) -> Tree<'a> {
        let centres: Vec<[f64; 3]> = tris
            .iter()
            .map(|t| [0, 1, 2].map(|a| (t[0][a] + t[1][a] + t[2][a]) / 3.0))
            .collect();
        let mut tree = Tree {
            tris,
            nodes: Vec::with_capacity(tris.len() / LEAF * 2 + 1),
            order: (0..tris.len() as u32).collect(),
        };
        tree.build(0, tris.len(), &centres);
        tree
    }

    fn build(&mut self, start: usize, end: usize, centres: &[[f64; 3]]) -> usize {
        let (mut min, mut max) = ([f64::MAX; 3], [f64::MIN; 3]);
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for &i in &self.order[start..end] {
            for v in &self.tris[i as usize] {
                for a in 0..3 {
                    min[a] = min[a].min(v[a]);
                    max[a] = max[a].max(v[a]);
                }
            }
            let c = centres[i as usize];
            for a in 0..3 {
                lo[a] = lo[a].min(c[a]);
                hi[a] = hi[a].max(c[a]);
            }
        }
        let index = self.nodes.len();
        self.nodes.push(Node {
            min,
            max,
            at: start as u32,
            count: (end - start) as u32,
        });
        let axis = (0..3)
            .max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b])))
            .unwrap_or(0);
        if end - start <= LEAF || hi[axis] <= lo[axis] {
            return index;
        }
        let mid = (start + end) / 2;
        self.order[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            centres[a as usize][axis].total_cmp(&centres[b as usize][axis])
        });
        self.build(start, mid, centres);
        let second = self.build(mid, end, centres);
        self.nodes[index].at = second as u32;
        self.nodes[index].count = 0;
        index
    }

    /// Calls `hit` with the distance along the ray to each triangle it meets (but
    /// `skip`) and that triangle, up to `limit`; `hit` returns the new limit.
    pub(crate) fn walk(
        &self,
        from: Vec3d,
        d: Vec3d,
        skip: usize,
        mut limit: f64,
        mut hit: impl FnMut(f64, usize) -> f64,
    ) {
        let inv = d.map(|c| 1.0 / c);
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            if !meets(node, from, inv, limit) {
                continue;
            }
            if node.count == 0 {
                stack.push(n + 1);
                stack.push(node.at as usize);
                continue;
            }
            let first = node.at as usize;
            for &i in &self.order[first..first + node.count as usize] {
                if i as usize == skip {
                    continue;
                }
                if let Some(t) = crossing(&self.tris[i as usize], from, d)
                    && t <= limit
                {
                    limit = hit(t, i as usize);
                }
            }
        }
    }

    /// Distance to the nearest triangle along the ray, if it meets one.
    fn first(&self, from: Vec3d, d: Vec3d, skip: usize) -> Option<f64> {
        let mut best = f64::INFINITY;
        self.walk(from, d, skip, f64::INFINITY, |t, _| {
            best = best.min(t);
            best
        });
        best.is_finite().then_some(best)
    }

    /// Times the ray crosses the surface, hits closer than `same` counted once.
    fn crossings(&self, from: Vec3d, d: Vec3d, skip: usize, same: f64) -> usize {
        let mut all = Vec::new();
        self.walk(from, d, skip, f64::INFINITY, |t, _| {
            all.push(t);
            f64::INFINITY
        });
        all.sort_by(f64::total_cmp);
        all.windows(2).filter(|w| w[1] - w[0] > same).count() + usize::from(!all.is_empty())
    }
}

type Vec3d = [f64; 3];

/// The ray meets the node's box before `limit` (slab test).
fn meets(node: &Node, from: Vec3d, inv: Vec3d, limit: f64) -> bool {
    let (mut near, mut far) = (0.0f64, limit);
    for a in 0..3 {
        let t1 = (node.min[a] - from[a]) * inv[a];
        let t2 = (node.max[a] - from[a]) * inv[a];
        // NaN (a ray along the box's face) keeps the bounds as they are.
        near = near.max(t1.min(t2));
        far = far.min(t1.max(t2));
    }
    near <= far
}

/// Distance along the ray to the triangle, if it meets it ahead (Möller–Trumbore).
pub(crate) fn crossing(t: &[[f64; 3]; 3], from: Vec3d, d: Vec3d) -> Option<f64> {
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-18 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(from, t[0]);
    let u = dot(s, p) * inv;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > 1e-9).then_some(t)
}

fn add(a: Vec3d, b: Vec3d) -> Vec3d {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vec3d, b: Vec3d) -> Vec3d {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: Vec3d, s: f64) -> Vec3d {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: Vec3d, b: Vec3d) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3d, b: Vec3d) -> Vec3d {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    /// A closed box from `lo` to `hi`, facing out, each face split in a grid of
    /// `n` by `n` squares.
    fn cuboid(mesh: &mut Mesh, lo: [f32; 3], hi: [f32; 3], n: usize, inward: bool) {
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for side in [false, true] {
                for i in 0..n {
                    for j in 0..n {
                        let at = |a: usize, b: usize| {
                            let mut p = [0.0; 3];
                            p[axis] = if side { hi[axis] } else { lo[axis] };
                            p[u] = lo[u] + (hi[u] - lo[u]) * a as f32 / n as f32;
                            p[v] = lo[v] + (hi[v] - lo[v]) * b as f32 / n as f32;
                            p
                        };
                        let quad = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
                        let flip = side == inward;
                        for t in [[0, 1, 2], [0, 2, 3]] {
                            let mut tri = t.map(|k| quad[k]);
                            if flip {
                                tri.swap(1, 2);
                            }
                            mesh.push(&tri);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_plate_is_as_thick_as_it_is() {
        let mut mesh = Mesh::default();
        cuboid(&mut mesh, [0.0; 3], [20.0, 20.0, 0.5], 4, false);
        let walls = thickness(&mesh, [1.0; 3]);
        // The large faces sit on a wall half a millimetre thick.
        let thin = walls.iter().filter(|w| (*w - 0.5).abs() < 0.01).count();
        assert!(thin >= 2 * 4 * 4 * 2 - 8, "{walls:?}");
    }

    #[test]
    fn scale_and_winding_do_not_matter() {
        let mut mesh = Mesh::default();
        cuboid(&mut mesh, [0.0; 3], [10.0, 10.0, 1.0], 3, false);
        // Flip half of the triangles.
        let mut flipped = Mesh::default();
        for (i, t) in mesh.positions.as_chunks::<9>().0.iter().enumerate() {
            let mut tri = [[t[0], t[1], t[2]], [t[3], t[4], t[5]], [t[6], t[7], t[8]]];
            if i % 2 == 0 {
                tri.swap(1, 2);
            }
            flipped.push(&tri);
        }
        let walls = thickness(&flipped, [1.0, 1.0, 2.0]);
        let thin = walls.iter().filter(|w| (*w - 2.0).abs() < 0.02).count();
        assert!(thin >= 2 * 3 * 3 * 2 - 8, "{walls:?}");
    }

    #[test]
    fn a_hollow_box_is_as_thick_as_its_wall() {
        let mut mesh = Mesh::default();
        cuboid(&mut mesh, [0.0; 3], [10.0; 3], 4, false);
        cuboid(&mut mesh, [1.5; 3], [8.5; 3], 4, true);
        let walls = thickness(&mesh, [1.0; 3]);
        let median = {
            let mut w = walls.clone();
            w.sort_by(f32::total_cmp);
            w[w.len() / 2]
        };
        assert!((median - 1.5).abs() < 0.05, "{median}");
    }
}
