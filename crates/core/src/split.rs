//! Closing the cuts between segment parts, for the split preview: where two parts
//! meet, the border they share is filled with a flat-ish cap, the same cap for both
//! (each facing out of its own part), so every part shown apart looks solid. The
//! model itself is never changed.
//!
//! How: the surface is welded, and the edges where two parts meet are gathered per
//! pair of parts. They must make clean closed loops (every corner on two of them);
//! the loops are laid on the plane that fits them best, and a constrained Delaunay
//! triangulation (spade) with the loop edges as constraints fills them, keeping the
//! triangles inside an odd number of loops, so a ring-shaped cut gets a ring-shaped
//! cap. Loops that branch, end open, bend too far from flat or cross themselves in
//! that plane are left open and reported: a wrong cap would be worse than none.

use std::collections::HashMap;

use spade::{ConstrainedDelaunayTriangulation, HasPosition, Point2, Triangulation};

use crate::mesh::{Triangle, TriangleSource, Vec3};
use crate::segment::Surface;

/// A cut farther than this from flat, as a share of its width, is left open.
const MAX_BEND: f64 = 0.35;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Caps {
    /// Per part: the cap triangles closing its cuts, 9 floats each, facing out of it.
    pub caps: Vec<(u16, Vec<f32>)>,
    /// Pairs of parts whose shared cut could not be closed.
    pub open: Vec<(u16, u16)>,
}

/// Caps for the cuts between the parts of `src`, labelled one part per triangle.
pub fn caps(src: &dyn TriangleSource, labels: &[u16]) -> Caps {
    let mut tris: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(*t));
    if tris.is_empty() || labels.len() != tris.len() {
        return Caps::default();
    }
    let surface = Surface::weld(&tris);

    // The surface centre of each part, to tell which side of a cap faces out of it.
    let parts = labels.iter().copied().max().map_or(0, |m| m as usize + 1);
    let mut centre = vec![[0f64; 4]; parts];
    for (t, tri) in tris.iter().enumerate() {
        let area = area(tri);
        let c = &mut centre[labels[t] as usize];
        for a in 0..3 {
            c[a] += area * (tri[0][a] + tri[1][a] + tri[2][a]) as f64 / 3.0;
        }
        c[3] += area;
    }
    let centre: Vec<[f64; 3]> = centre
        .iter()
        .map(|c| [0, 1, 2].map(|a| if c[3] > 0.0 { c[a] / c[3] } else { 0.0 }))
        .collect();

    // The edges where two parts meet, per pair of parts.
    let mut borders: HashMap<(u16, u16), Vec<[u32; 2]>> = HashMap::new();
    for &[u, v, a, b] in &surface.seams {
        let (la, lb) = (labels[a as usize], labels[b as usize]);
        if la != lb {
            borders.entry((la.min(lb), la.max(lb))).or_default().push([u, v]);
        }
    }
    let mut pairs: Vec<(u16, u16)> = borders.keys().copied().collect();
    pairs.sort_unstable();

    let mut out: HashMap<u16, Vec<f32>> = HashMap::new();
    let mut open = Vec::new();
    for pair in pairs {
        let Some(loops) = trace_loops(&borders[&pair]) else {
            open.push(pair);
            continue;
        };
        let Some(cap) = fill(&loops, &surface.points) else {
            open.push(pair);
            continue;
        };
        // Facing out of the first part: away from its centre.
        let (a, b) = pair;
        let mid = cap_centre(&cap, &surface.points);
        let normal = cap_normal(&cap, &surface.points);
        let away = [0, 1, 2].map(|i| mid[i] - centre[a as usize][i]);
        let flip = normal.iter().zip(&away).map(|(n, d)| n * d).sum::<f64>() < 0.0;
        for (part, reversed) in [(a, flip), (b, !flip)] {
            let list = out.entry(part).or_default();
            for &[p, q, r] in &cap {
                let order = if reversed { [p, r, q] } else { [p, q, r] };
                for v in order {
                    list.extend_from_slice(&surface.points[v as usize]);
                }
            }
        }
    }
    let mut caps: Vec<(u16, Vec<f32>)> = out.into_iter().collect();
    caps.sort_unstable_by_key(|(part, _)| *part);
    Caps { caps, open }
}

/// The closed loops a set of edges makes, or None when some corner is not on
/// exactly two of them (a branch, a pinch or an open end).
fn trace_loops(edges: &[[u32; 2]]) -> Option<Vec<Vec<u32>>> {
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for &[u, v] in edges {
        next.entry(u).or_default().push(v);
        next.entry(v).or_default().push(u);
    }
    if next.values().any(|n| n.len() != 2) {
        return None;
    }
    let mut starts: Vec<u32> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut seen: HashMap<u32, bool> = HashMap::new();
    let mut loops = Vec::new();
    for start in starts {
        if seen.contains_key(&start) {
            continue;
        }
        let mut cycle = vec![start];
        seen.insert(start, true);
        let (mut prev, mut at) = (start, next[&start][0]);
        while at != start {
            if seen.insert(at, true).is_some() {
                return None;
            }
            cycle.push(at);
            let n = &next[&at];
            let step = if n[0] == prev { n[1] } else { n[0] };
            prev = at;
            at = step;
        }
        if cycle.len() < 3 {
            return None;
        }
        loops.push(cycle);
    }
    Some(loops)
}

/// A corner of a loop laid on its plane, with its welded index.
struct Corner {
    position: Point2<f64>,
    id: u32,
}

impl HasPosition for Corner {
    type Scalar = f64;
    fn position(&self) -> Point2<f64> {
        self.position
    }
}

/// Triangles (welded corner indices) filling `loops`, or None if they cannot be
/// filled cleanly on one plane.
fn fill(loops: &[Vec<u32>], points: &[Vec3]) -> Option<Vec<[u32; 3]>> {
    let at = |v: u32| points[v as usize].map(f64::from);
    // The plane: Newell's normal of the longest loop, through the mean corner.
    let longest = loops.iter().max_by_key(|l| l.len())?;
    let mut normal = [0f64; 3];
    for (i, &v) in longest.iter().enumerate() {
        let (p, q) = (at(v), at(longest[(i + 1) % longest.len()]));
        normal[0] += (p[1] - q[1]) * (p[2] + q[2]);
        normal[1] += (p[2] - q[2]) * (p[0] + q[0]);
        normal[2] += (p[0] - q[0]) * (p[1] + q[1]);
    }
    let length = dot(normal, normal).sqrt();
    if length == 0.0 {
        return None;
    }
    let n = normal.map(|c| c / length);
    let all: Vec<u32> = loops.iter().flatten().copied().collect();
    let mut mean = [0f64; 3];
    for &v in &all {
        let p = at(v);
        for a in 0..3 {
            mean[a] += p[a] / all.len() as f64;
        }
    }
    // A basis on the plane.
    let helper = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = normalize(cross(n, helper));
    let w = cross(n, u);

    // Too far from flat, the cap would cut through the model.
    let (mut lo, mut hi, mut bend) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2], 0f64);
    let flat: HashMap<u32, Point2<f64>> = all
        .iter()
        .map(|&v| {
            let d = sub(at(v), mean);
            let (x, y) = (dot(d, u), dot(d, w));
            lo = [lo[0].min(x), lo[1].min(y)];
            hi = [hi[0].max(x), hi[1].max(y)];
            bend = bend.max(dot(d, n).abs());
            (v, Point2::new(x, y))
        })
        .collect();
    let width = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if width <= 0.0 || bend > MAX_BEND * width {
        return None;
    }

    let mut cdt: ConstrainedDelaunayTriangulation<Corner> = ConstrainedDelaunayTriangulation::new();
    let mut handles = HashMap::new();
    for &v in &all {
        let handle = cdt
            .insert(Corner {
                position: flat[&v],
                id: v,
            })
            .ok()?;
        // Two corners landing on one spot: the loop folds over in this plane.
        if cdt.vertex(handle).data().id != v {
            return None;
        }
        handles.insert(v, handle);
    }
    let corners = cdt.num_vertices();
    for cycle in loops {
        for (i, &v) in cycle.iter().enumerate() {
            let (a, b) = (handles[&v], handles[&cycle[(i + 1) % cycle.len()]]);
            // Crossing another loop edge: the cut crosses itself in this plane.
            if !cdt.can_add_constraint(a, b) {
                return None;
            }
            cdt.add_constraint(a, b);
        }
    }
    if cdt.num_vertices() != corners {
        return None;
    }

    // Inside an odd number of loops: inside the cut (a ring's hole stays open).
    let polygons: Vec<Vec<Point2<f64>>> = loops
        .iter()
        .map(|l| l.iter().map(|v| flat[v]).collect())
        .collect();
    let mut triangles = Vec::new();
    for face in cdt.inner_faces() {
        let [a, b, c] = face.vertices();
        let [pa, pb, pc] = [a.position(), b.position(), c.position()];
        let mid = Point2::new((pa.x + pb.x + pc.x) / 3.0, (pa.y + pb.y + pc.y) / 3.0);
        let inside = polygons.iter().filter(|p| contains(p, mid)).count() % 2 == 1;
        if inside {
            triangles.push([a.data().id, b.data().id, c.data().id]);
        }
    }
    if triangles.is_empty() {
        None
    } else {
        Some(triangles)
    }
}

/// Whether `p` lies inside the polygon (even-odd rule).
fn contains(polygon: &[Point2<f64>], p: Point2<f64>) -> bool {
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let (a, b) = (polygon[i], polygon[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn cap_centre(cap: &[[u32; 3]], points: &[Vec3]) -> [f64; 3] {
    let mut c = [0f64; 3];
    let n = (cap.len() * 3) as f64;
    for &v in cap.iter().flatten() {
        for a in 0..3 {
            c[a] += points[v as usize][a] as f64 / n;
        }
    }
    c
}

/// Area-weighted normal of the cap as triangulated (counter-clockwise on its plane).
fn cap_normal(cap: &[[u32; 3]], points: &[Vec3]) -> [f64; 3] {
    let at = |v: u32| points[v as usize].map(f64::from);
    let mut n = [0f64; 3];
    for &[p, q, r] in cap {
        let c = cross(sub(at(q), at(p)), sub(at(r), at(p)));
        for a in 0..3 {
            n[a] += c[a];
        }
    }
    n
}

fn area(t: &Triangle) -> f64 {
    let at = |v: Vec3| v.map(f64::from);
    let c = cross(sub(at(t[1]), at(t[0])), sub(at(t[2]), at(t[0])));
    dot(c, c).sqrt() / 2.0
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
    a.map(|c| c / l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    /// A closed tube along z from 0 to `rings`, with fan caps at both ends.
    fn capsule(segments: usize, rings: usize) -> Mesh {
        let at = |k: usize, z: usize| {
            let a = k as f32 / segments as f32 * std::f32::consts::TAU;
            [10.0 * a.cos(), 10.0 * a.sin(), z as f32]
        };
        let mut m = Mesh::default();
        for z in 0..rings {
            for k in 0..segments {
                m.push(&[at(k, z), at(k + 1, z), at(k + 1, z + 1)]);
                m.push(&[at(k, z), at(k + 1, z + 1), at(k, z + 1)]);
            }
        }
        for k in 0..segments {
            m.push(&[[0.0, 0.0, 0.0], at(k + 1, 0), at(k, 0)]);
            m.push(&[[0.0, 0.0, rings as f32], at(k, rings), at(k + 1, rings)]);
        }
        m
    }

    /// Bottom half of the tube (and its bottom fan) part 0, the rest part 1.
    fn halves(m: &Mesh, middle: f32) -> Vec<u16> {
        m.positions
            .as_chunks::<9>()
            .0
            .iter()
            .map(|c| u16::from((c[2] + c[5] + c[8]) / 3.0 > middle))
            .collect()
    }

    fn signed_volume(positions: &[f32], centre: [f32; 3]) -> f64 {
        positions
            .as_chunks::<9>()
            .0
            .iter()
            .map(|c| {
                let p =
                    |i: usize| [c[i] - centre[0], c[i + 1] - centre[1], c[i + 2] - centre[2]].map(f64::from);
                dot(p(0), cross(p(3), p(6))) / 6.0
            })
            .sum()
    }

    #[test]
    fn a_ring_cut_gets_one_disc_for_each_side() {
        let m = capsule(32, 8);
        let s = caps(&m, &halves(&m, 4.0));
        assert!(s.open.is_empty(), "{:?}", s.open);
        assert_eq!(s.caps.len(), 2);
        // A disc of radius 10 (as a 32-gon): about 312 mm², on both sides.
        for (_, cap) in &s.caps {
            let area: f64 = cap
                .as_chunks::<9>()
                .0
                .iter()
                .map(|c| area(&[[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]]))
                .sum();
            assert!((area - 312.1).abs() < 1.0, "{area}");
            assert!(cap.as_chunks::<3>().0.iter().all(|v| (v[2] - 4.0).abs() < 1e-5));
        }
    }

    #[test]
    fn caps_face_out_of_their_part() {
        // Each cap faces away from its part: seen from the part's centre, its
        // triangles turn the other way, so their signed volume is negative.
        let m = capsule(32, 8);
        let s = caps(&m, &halves(&m, 4.0));
        let below = signed_volume(&s.caps[0].1, [0.0, 0.0, 2.0]);
        let above = signed_volume(&s.caps[1].1, [0.0, 0.0, 6.0]);
        assert!(below > 0.0 && above > 0.0, "{below} {above}");
    }

    #[test]
    fn a_band_touching_twice_is_left_open() {
        // Part 1 is a stripe down one side touching part 0 along two open lines
        // that end at the tube's mouths: no closed loop, so the cut stays open.
        let mut m = Mesh::default();
        let at = |k: usize, z: usize| {
            let a = k as f32 / 32.0 * std::f32::consts::TAU;
            [10.0 * a.cos(), 10.0 * a.sin(), z as f32]
        };
        for z in 0..4 {
            for k in 0..32 {
                m.push(&[at(k, z), at(k + 1, z), at(k + 1, z + 1)]);
                m.push(&[at(k, z), at(k + 1, z + 1), at(k, z + 1)]);
            }
        }
        let labels: Vec<u16> = (0..m.positions.len() / 9)
            .map(|t| u16::from((t / 2) % 32 < 8))
            .collect();
        let s = caps(&m, &labels);
        assert_eq!(s.open, vec![(0, 1)]);
        assert!(s.caps.is_empty());
    }

    #[test]
    fn ring_loops_keep_their_hole() {
        // An annulus between radii 4 and 10 at z = 0, given as two loops.
        let ring = |r: f32, n: usize| -> Vec<Vec3> {
            (0..n)
                .map(|k| {
                    let a = k as f32 / n as f32 * std::f32::consts::TAU;
                    [r * a.cos(), r * a.sin(), 0.0]
                })
                .collect()
        };
        let mut points = ring(10.0, 32);
        points.extend(ring(4.0, 16));
        let loops = vec![(0..32).collect::<Vec<u32>>(), (32..48).collect()];
        let cap = fill(&loops, &points).unwrap();
        let area: f64 = cap
            .iter()
            .map(|&[a, b, c]| area(&[points[a as usize], points[b as usize], points[c as usize]]))
            .sum();
        // 32-gon of radius 10 minus 16-gon of radius 4.
        assert!((area - (312.1 - 48.98)).abs() < 1.0, "{area}");
    }
}
