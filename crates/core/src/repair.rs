//! Checks a model for what slicers warn about before printing: separate shells,
//! shells inside others, holes (open edges), edges shared by more than two
//! triangles (non-manifold), triangles facing the wrong way, and degenerate or
//! duplicated triangles; and repairs a copy for the view (`fix`). The file itself
//! is never changed.
//!
//! How: the surface is welded (`Surface`). Shells are the pieces joined by shared
//! edges. In each shell the facing of every triangle is carried across the edges
//! shared by two triangles: an edge must run one way in one triangle and the other
//! way in the next. Triangles that disagree with most of their shell are flipped;
//! a closed shell whose volume comes out negative is inside out. A point is inside a
//! closed shell when a ray up from it crosses that shell an odd number of times; a
//! shell is inside another when all its probe points are, crossing it when some are.

use std::collections::HashMap;

use rayon::prelude::*;

use crate::mesh::{Mesh, Triangle, TriangleSource, Vec3};
use crate::segment::Surface;

/// Triangle flags in `Report::flags`.
pub const DEGENERATE: u8 = 1;
pub const DUPLICATE: u8 = 2;
pub const FLIPPED: u8 = 4;

/// Triangles with a doubled area under this (mm²) have no area to print.
const NO_AREA: f64 = 1e-12;
/// Points of each shell tested for lying inside another.
const PROBES: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct Shell {
    pub triangles: usize,
    /// Enclosed volume in mm³ (from the facing most of its triangles agree on);
    /// only meaningful when closed.
    pub volume: f64,
    /// Edges of this shell that only one triangle uses.
    pub open_edges: usize,
    /// Inside another closed shell.
    pub inside: bool,
    /// Partly inside another closed shell: the two cross each other.
    pub crossing: bool,
    /// Closed, not inside another, but facing inwards.
    pub inverted: bool,
}

#[derive(Debug, Default)]
pub struct Report {
    /// Largest first.
    pub shells: Vec<Shell>,
    /// The shell of each triangle (an index into `shells`).
    pub labels: Vec<u16>,
    /// `DEGENERATE`, `DUPLICATE` and `FLIPPED` per triangle.
    pub flags: Vec<u8>,
    /// Edges used by one triangle, as 6 floats each (two corners).
    pub open: Vec<f32>,
    /// Edges used by more than two triangles, as 6 floats each.
    pub non_manifold: Vec<f32>,
    /// Closed runs of open edges.
    pub holes: usize,
    pub degenerate: usize,
    pub duplicate: usize,
    pub flipped: usize,
}

pub fn check(src: &dyn TriangleSource) -> Report {
    let mut tris: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(*t));
    if tris.is_empty() {
        return Report::default();
    }
    let surface = Surface::weld(&tris);
    let corners = &surface.corners;
    let n = tris.len();

    let mut flags = vec![0u8; n];
    let mut seen: HashMap<[u32; 3], ()> = HashMap::with_capacity(n);
    for (t, c) in corners.iter().enumerate() {
        if c[0] == c[1] || c[1] == c[2] || c[0] == c[2] || doubled_area(&tris[t]) < NO_AREA {
            flags[t] |= DEGENERATE;
        }
        let mut key = *c;
        key.sort_unstable();
        if seen.insert(key, ()).is_some() {
            flags[t] |= DUPLICATE;
        }
    }

    // Each edge, with the triangles using it and whether it runs low to high there.
    let mut edges: HashMap<(u32, u32), Vec<(u32, bool)>> = HashMap::with_capacity(n * 3 / 2);
    for (t, c) in corners.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            if a != b {
                edges
                    .entry((a.min(b), a.max(b)))
                    .or_default()
                    .push((t as u32, a < b));
            }
        }
    }

    // Shells: pieces joined by shared edges. A triangle with every corner welded
    // into one joins whatever touches that corner.
    let mut shells = UnionFind::new(n);
    for (t, across) in surface.across.iter().enumerate() {
        for &u in across {
            shells.join(t, u as usize);
        }
    }
    for (t, c) in corners.iter().enumerate() {
        if c[0] == c[1]
            && c[1] == c[2]
            && let Some(&u) = surface.around[c[0] as usize].iter().find(|&&u| u as usize != t)
        {
            shells.join(t, u as usize);
        }
    }
    let roots: Vec<usize> = (0..n).map(|t| shells.find(t)).collect();
    let mut index: HashMap<usize, usize> = HashMap::new();
    let raw: Vec<usize> = roots
        .iter()
        .map(|&r| {
            let next = index.len();
            *index.entry(r).or_insert(next)
        })
        .collect();
    let count = index.len();

    // Facing: carried across the edges shared by exactly two triangles.
    let mut next_to: Vec<Vec<(u32, bool)>> = vec![Vec::new(); n];
    let mut open_edges = vec![0usize; count];
    let mut open: Vec<f32> = Vec::new();
    let mut non_manifold: Vec<f32> = Vec::new();
    let mut loose: Vec<(u32, u32)> = Vec::new();
    let mut keys: Vec<&(u32, u32)> = edges.keys().collect();
    // Hash maps iterate in a different order on every run; sorted, the same model
    // always gives the same report.
    keys.sort_unstable();
    for key in keys {
        let users = &edges[key];
        let line = || {
            let (a, b) = (surface.points[key.0 as usize], surface.points[key.1 as usize]);
            [a[0], a[1], a[2], b[0], b[1], b[2]]
        };
        match users.len() {
            1 => {
                open_edges[raw[users[0].0 as usize]] += 1;
                open.extend(line());
                loose.push(*key);
            }
            2 => {
                let [(t, a), (u, b)] = [users[0], users[1]];
                // Running the same way in both means one of them is turned over.
                let same = a == b;
                next_to[t as usize].push((u, same));
                next_to[u as usize].push((t, same));
            }
            _ => non_manifold.extend(line()),
        }
    }

    let mut facing = vec![0i8; n];
    let mut minority = vec![false; n];
    let mut volume = vec![0f64; count];
    for start in 0..n {
        if facing[start] != 0 {
            continue;
        }
        facing[start] = 1;
        let mut piece = vec![start];
        let mut stack = vec![start];
        while let Some(t) = stack.pop() {
            for &(u, turned) in &next_to[t] {
                let u = u as usize;
                if facing[u] == 0 {
                    facing[u] = if turned { -facing[t] } else { facing[t] };
                    piece.push(u);
                    stack.push(u);
                }
            }
        }
        let ahead = piece.iter().filter(|&&t| facing[t] > 0).count();
        // Most of the piece sets the facing; ties keep the triangles as they are.
        let keep = if ahead * 2 >= piece.len() { 1 } else { -1 };
        for &t in &piece {
            if facing[t] != keep {
                minority[t] = true;
            }
            let signed = signed_volume(&tris[t]);
            volume[raw[t]] += if minority[t] { -signed } else { signed };
        }
    }
    for t in 0..n {
        if minority[t] && flags[t] & DEGENERATE == 0 {
            flags[t] |= FLIPPED;
        }
    }

    let mut sizes = vec![0usize; count];
    for &s in &raw {
        sizes[s] += 1;
    }
    let closed: Vec<bool> = open_edges.iter().map(|&e| e == 0).collect();
    let placed = placement(&tris, &raw, &flags, &closed, count);

    // Largest first: by volume, then by triangles for open shells.
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&a, &b| {
        volume[b]
            .abs()
            .total_cmp(&volume[a].abs())
            .then(sizes[b].cmp(&sizes[a]))
            .then(a.cmp(&b))
    });
    let mut rank = vec![0usize; count];
    for (i, &s) in order.iter().enumerate() {
        rank[s] = i;
    }
    let shells: Vec<Shell> = order
        .iter()
        .map(|&s| Shell {
            triangles: sizes[s],
            volume: volume[s].abs(),
            open_edges: open_edges[s],
            inside: placed[s].0,
            crossing: placed[s].1,
            inverted: closed[s] && !placed[s].0 && volume[s] < 0.0,
        })
        .collect();
    let labels = raw
        .iter()
        .map(|&s| rank[s].min(u16::MAX as usize) as u16)
        .collect();

    Report {
        shells,
        labels,
        holes: holes(&loose),
        degenerate: flags.iter().filter(|&&f| f & DEGENERATE != 0).count(),
        duplicate: flags.iter().filter(|&&f| f & DUPLICATE != 0).count(),
        flipped: flags.iter().filter(|&&f| f & FLIPPED != 0).count(),
        flags,
        open,
        non_manifold,
    }
}

/// Shells smaller than this share of the largest one's volume, and of the model's
/// triangles, are specks to remove.
const SPECK: f64 = 1e-3;

/// What `fix` did to the model.
#[derive(Debug, Default, PartialEq)]
pub struct Fixes {
    /// Shells inside another and specks, removed.
    pub shells: usize,
    /// Degenerate, duplicated and flap triangles removed.
    pub triangles: usize,
    /// Triangles turned to face out.
    pub flipped: usize,
    /// Holes closed.
    pub holes: usize,
}

/// A repaired copy of the model, as slicers repair it: shells inside others and
/// specks removed, degenerate and duplicated triangles dropped, flipped triangles
/// and inside-out shells turned to face out, holes closed with the least-area
/// patch. Edges shared by more than two triangles and crossing shells stay.
/// Returns the copy, what was done and the check of the copy.
pub fn fix(src: &dyn TriangleSource) -> (Mesh, Fixes, Report) {
    let report = check(src);
    let mut fixes = Fixes::default();
    let mut tris: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    let mut t = 0;
    src.for_each_triangle(&mut |tri| {
        let (flags, shell) = (report.flags[t], report.labels[t] as usize);
        t += 1;
        if flags & (DEGENERATE | DUPLICATE) != 0 {
            fixes.triangles += 1;
            return;
        }
        let inverted = report.shells.get(shell).is_some_and(|s| s.inverted);
        let mut tri = *tri;
        if (flags & FLIPPED != 0) != inverted {
            tri.swap(1, 2);
            fixes.flipped += 1;
        }
        tris.push(tri);
    });
    let (trimmed, surface, uses) = trim_flaps(&mut tris);
    fixes.triangles += trimmed;
    let patches = close_holes(&surface, &uses);
    fixes.holes = patches.len();
    let mut closed = Mesh::default();
    for tri in tris.iter().chain(patches.iter().flatten()) {
        closed.push(tri);
    }

    // Shells closed now tell better what lies inside them.
    let report = check(&closed);
    let main = report.shells.first().map_or(0.0, |s| s.volume);
    let total = report.labels.len() as f64;
    let removed: Vec<bool> = report
        .shells
        .iter()
        .enumerate()
        .map(|(i, s)| {
            i > 0 && (s.inside || (s.volume < main * SPECK && (s.triangles as f64) < total * SPECK))
        })
        .collect();
    fixes.shells = removed.iter().filter(|&&r| r).count();
    if fixes.shells == 0 {
        return (closed, fixes, report);
    }
    let mut mesh = Mesh::default();
    for (tri, &shell) in closed.positions.chunks(9).zip(&report.labels) {
        if !removed.get(shell as usize).copied().unwrap_or(false) {
            mesh.positions.extend_from_slice(tri);
        }
    }
    let after = check(&mesh);
    (mesh, fixes, after)
}

/// Rounds of trimming flaps before closing holes.
const FLAP_ROUNDS: usize = 4;

/// The welded surface and how many triangles use each edge.
fn open_edges_of(tris: &[Triangle]) -> (Surface, HashMap<(u32, u32), u32>) {
    let surface = Surface::weld(tris);
    let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
    for c in &surface.corners {
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            if a != b {
                *uses.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    (surface, uses)
}

/// Removes flaps: triangles with two or more open edges, sticking into a hole. The
/// least-area patch would lay a triangle right over them, the other way round.
/// Returns how many were removed, and the surface left with its edge uses.
fn trim_flaps(tris: &mut Vec<Triangle>) -> (usize, Surface, HashMap<(u32, u32), u32>) {
    let before = tris.len();
    let mut round = 0;
    loop {
        let (surface, uses) = open_edges_of(tris);
        let flap: Vec<bool> = surface
            .corners
            .iter()
            .map(|c| {
                (0..3)
                    .filter(|&k| {
                        let (a, b) = (c[k], c[(k + 1) % 3]);
                        a != b && uses[&(a.min(b), a.max(b))] == 1
                    })
                    .count()
                    >= 2
            })
            .collect();
        if round == FLAP_ROUNDS || !flap.contains(&true) {
            return (before - tris.len(), surface, uses);
        }
        round += 1;
        let mut t = 0;
        tris.retain(|_| {
            t += 1;
            !flap[t - 1]
        });
    }
}

/// Patches closing every hole of `tris`, facing as the triangles around them.
pub(crate) fn patches(tris: &[Triangle]) -> Vec<Triangle> {
    if tris.is_empty() {
        return Vec::new();
    }
    let (surface, uses) = open_edges_of(tris);
    close_holes(&surface, &uses).into_iter().flatten().collect()
}

/// Patches for every hole: each run of open edges followed against the way its
/// triangle runs it, so the patch faces the same way, and filled with the
/// least-area triangulation.
fn close_holes(surface: &Surface, uses: &HashMap<(u32, u32), u32>) -> Vec<Vec<Triangle>> {
    // Open edges, turned around: from each corner, where the hole goes next.
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for c in &surface.corners {
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            if a != b && uses[&(a.min(b), a.max(b))] == 1 {
                next.entry(b).or_default().push(a);
            }
        }
    }
    let mut starts: Vec<u32> = next.keys().copied().collect();
    // Hash maps iterate in a different order on every run.
    starts.sort_unstable();
    let mut patches = Vec::new();
    for start in starts {
        while next.get(&start).is_some_and(|n| !n.is_empty()) {
            let mut cycle = vec![start];
            let mut at = start;
            while let Some(to) = next.get_mut(&at).and_then(|n| n.pop()) {
                // Back at a corner already passed: the stretch since then is a loop
                // (where two holes touch at a corner, each gets its own patch).
                if let Some(i) = cycle.iter().position(|&c| c == to) {
                    patches.push(patch(&cycle.split_off(i), &surface.points));
                    if cycle.is_empty() {
                        break;
                    }
                }
                cycle.push(to);
                at = to;
            }
        }
    }
    patches.retain(|p| !p.is_empty());
    patches
}

fn patch(cycle: &[u32], points: &[Vec3]) -> Vec<Triangle> {
    if cycle.len() < 3 {
        return Vec::new();
    }
    crate::split::fill_minimal(cycle, points)
        .into_iter()
        .map(|f| f.map(|v| points[v as usize]))
        .collect()
}

/// Runs of open edges: the pieces they make when joined at their corners.
fn holes(loose: &[(u32, u32)]) -> usize {
    let mut ids: HashMap<u32, usize> = HashMap::new();
    for &(a, b) in loose {
        for c in [a, b] {
            let next = ids.len();
            ids.entry(c).or_insert(next);
        }
    }
    let mut runs = UnionFind::new(ids.len());
    for &(a, b) in loose {
        runs.join(ids[&a], ids[&b]);
    }
    (0..ids.len()).filter(|&i| runs.find(i) == i).count()
}

/// Where each shell lies against the closed shells: inside one when every probe
/// point of it is, crossing one when only some are. A point is inside when a ray
/// straight up from it crosses the shell an odd number of times. Triangles are
/// bucketed on a grid over the plan view so each ray only meets those above its cell.
fn placement(
    tris: &[Triangle],
    shell: &[usize],
    flags: &[u8],
    closed: &[bool],
    count: usize,
) -> Vec<(bool, bool)> {
    if count < 2 || !closed.iter().any(|&c| c) {
        return vec![(false, false); count];
    }
    let mut members: Vec<Vec<u32>> = vec![Vec::new(); count];
    for (t, &s) in shell.iter().enumerate() {
        if flags[t] & DEGENERATE == 0 {
            members[s].push(t as u32);
        }
    }

    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for tri in tris {
        for v in tri {
            for a in 0..2 {
                lo[a] = lo[a].min(v[a]);
                hi[a] = hi[a].max(v[a]);
            }
        }
    }
    let cells = ((tris.len() as f64 / 8.0).sqrt() as usize).clamp(1, 1024);
    let size = [0, 1].map(|a| ((hi[a] - lo[a]) / cells as f32).max(1e-6));
    let cell = |v: f32, a: usize| (((v - lo[a]) / size[a]) as usize).min(cells - 1);
    let mut grid: Vec<Vec<u32>> = vec![Vec::new(); cells * cells];
    for (t, tri) in tris.iter().enumerate() {
        if !closed[shell[t]] || flags[t] & DEGENERATE != 0 {
            continue;
        }
        let x0 = cell(tri.iter().map(|v| v[0]).fold(f32::MAX, f32::min), 0);
        let x1 = cell(tri.iter().map(|v| v[0]).fold(f32::MIN, f32::max), 0);
        let y0 = cell(tri.iter().map(|v| v[1]).fold(f32::MAX, f32::min), 1);
        let y1 = cell(tri.iter().map(|v| v[1]).fold(f32::MIN, f32::max), 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                grid[y * cells + x].push(t as u32);
            }
        }
    }

    members
        .par_iter()
        .enumerate()
        .map(|(s, members)| {
            if members.is_empty() {
                return (false, false);
            }
            // Spread over the shell, as the file lists its triangles.
            let probes = members.len().min(PROBES);
            let mut within: HashMap<usize, usize> = HashMap::new();
            for i in 0..probes {
                let t = members[i * members.len() / probes] as usize;
                let p = centre(&tris[t]);
                let mut crossings: HashMap<usize, u32> = HashMap::new();
                for &u in &grid[cell(p[1] as f32, 1) * cells + cell(p[0] as f32, 0)] {
                    let other = shell[u as usize];
                    if other != s && above(&tris[u as usize], p) {
                        *crossings.entry(other).or_default() += 1;
                    }
                }
                for (other, c) in crossings {
                    if c % 2 == 1 {
                        *within.entry(other).or_default() += 1;
                    }
                }
            }
            let inside = within.values().any(|&n| n == probes);
            (inside, !inside && !within.is_empty())
        })
        .collect()
}

/// Whether the triangle crosses the vertical line through `p` above it.
fn above(t: &Triangle, p: [f64; 3]) -> bool {
    let v = t.map(|c| c.map(f64::from));
    let side = |a: [f64; 3], b: [f64; 3]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let w = [side(v[1], v[2]), side(v[2], v[0]), side(v[0], v[1])];
    let total = w[0] + w[1] + w[2];
    if total == 0.0 || !(w.iter().all(|&x| x >= 0.0) || w.iter().all(|&x| x <= 0.0)) {
        return false;
    }
    let z = (w[0] * v[0][2] + w[1] * v[1][2] + w[2] * v[2][2]) / total;
    z > p[2]
}

fn centre(t: &Triangle) -> [f64; 3] {
    [0, 1, 2].map(|a| (t[0][a] as f64 + t[1][a] as f64 + t[2][a] as f64) / 3.0)
}

fn doubled_area(t: &Triangle) -> f64 {
    let d = |i: usize| -> [f64; 3] { [0, 1, 2].map(|a| t[i][a] as f64 - t[0][a] as f64) };
    let (e1, e2) = (d(1), d(2));
    let n = [
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ];
    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

/// Volume of the tetrahedron from the origin to the triangle, signed by its facing.
fn signed_volume(t: &Triangle) -> f64 {
    let [a, b, c]: [Vec3; 3] = *t;
    let [a, b, c] = [a, b, c].map(|v| v.map(f64::from));
    (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]))
        / 6.0
}

struct UnionFind(Vec<usize>);

impl UnionFind {
    fn new(n: usize) -> Self {
        UnionFind((0..n).collect())
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed box from `lo` to `hi`, facing out.
    fn cube(mesh: &mut Mesh, lo: f32, hi: f32) {
        let p = |x: bool, y: bool, z: bool| [x, y, z].map(|b| if b { hi } else { lo });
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
        for [a, b, c, d] in quads {
            mesh.push(&[a, b, c]);
            mesh.push(&[a, c, d]);
        }
    }

    #[test]
    fn a_closed_box_is_clean() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 10.0);
        let report = check(&mesh);
        assert_eq!(report.shells.len(), 1);
        let shell = &report.shells[0];
        assert!((shell.volume - 1000.0).abs() < 1e-3, "{}", shell.volume);
        assert_eq!(
            (shell.open_edges, shell.inside, shell.inverted),
            (0, false, false)
        );
        assert_eq!(
            (report.holes, report.flipped, report.degenerate, report.duplicate),
            (0, 0, 0, 0)
        );
        assert!(report.open.is_empty() && report.non_manifold.is_empty());
    }

    #[test]
    fn a_box_in_a_box_is_an_inner_shell() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 10.0);
        cube(&mut mesh, 4.0, 6.0);
        let report = check(&mesh);
        assert_eq!(report.shells.len(), 2);
        assert!(!report.shells[0].inside);
        assert!(report.shells[1].inside);
        assert_eq!(report.labels[12..], [1; 12]);
    }

    #[test]
    fn holes_flips_and_bad_triangles_are_found() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 10.0);
        let mut tris: Vec<Triangle> = mesh
            .positions
            .chunks(9)
            .map(|c| [[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]])
            .collect();
        // Turn one over, take one out (a hole), double one and add a sliver.
        tris[0].swap(1, 2);
        tris.remove(11);
        tris.push(tris[3]);
        tris.push([[0.0, 0.0, 0.0]; 3]);
        let mut mesh = Mesh::default();
        for t in &tris {
            mesh.push(t);
        }
        let report = check(&mesh);
        assert_eq!(report.holes, 1);
        assert_eq!(report.open.len() / 6, 3);
        assert_eq!(report.flipped, 1);
        assert_eq!(report.flags[0] & FLIPPED, FLIPPED);
        assert_eq!(report.duplicate, 1);
        assert_eq!(report.degenerate, 1);
        assert!(!report.non_manifold.is_empty());
    }

    #[test]
    fn a_repaired_box_is_clean_and_closed() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 10.0);
        cube(&mut mesh, 4.0, 6.0);
        let mut tris: Vec<Triangle> = mesh
            .positions
            .chunks(9)
            .map(|c| [[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]])
            .collect();
        tris[0].swap(1, 2);
        tris.remove(11);
        tris.remove(10);
        tris.push(tris[3]);
        tris.push([[0.0, 0.0, 0.0]; 3]);
        let mut mesh = Mesh::default();
        for t in &tris {
            mesh.push(t);
        }
        let (fixed, fixes, after) = fix(&mesh);
        assert_eq!(
            fixes,
            Fixes {
                shells: 1,
                triangles: 2,
                flipped: 1,
                holes: 1
            }
        );
        assert_eq!(after.shells.len(), 1);
        assert!(
            (after.shells[0].volume - 1000.0).abs() < 1e-3,
            "{}",
            after.shells[0].volume
        );
        assert_eq!(
            (after.holes, after.flipped, after.degenerate, after.duplicate),
            (0, 0, 0, 0)
        );
        assert!(after.non_manifold.is_empty());
        assert_eq!(fixed.positions.len() / 9, 12);
    }

    #[test]
    fn an_inside_out_box_is_inverted() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 10.0);
        let mut turned = Mesh::default();
        for c in mesh.positions.chunks(9) {
            turned.push(&[[c[0], c[1], c[2]], [c[6], c[7], c[8]], [c[3], c[4], c[5]]]);
        }
        let report = check(&turned);
        assert!(report.shells[0].inverted);
        assert_eq!(report.flipped, 0);
    }
}
