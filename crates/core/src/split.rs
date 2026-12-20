//! Closing the cuts between segment parts, for the split preview: every part shown
//! apart gets caps over the holes left where it touched other parts, so it looks
//! solid. The model itself is never changed.
//!
//! How: the surface is welded and each part's border (the edges where it meets
//! another part) is traced into closed loops. A loop is laid on the plane that fits
//! it best and filled with a constrained Delaunay triangulation (spade), the loop
//! edges as constraints, keeping the triangles inside an odd number of loops, so a
//! ring-shaped cut gets a ring-shaped cap. A loop that runs along several neighbours
//! (where three parts meet) that cannot be filled whole is filled per neighbour: each
//! stretch closed by the chord between its ends, plus the polygon of the junctions,
//! a folded cap.
//!
//! A loop still too bent or crossing itself is moved onto a plane: the plane that
//! fits it cuts the surface near it, the section loop that matches the old border
//! becomes the new one (triangles crossing it are split in two sides), and the
//! triangles between the old and the new border change part. A plane section of a
//! closed surface always closes. Only the cuts that could not be moved stay open
//! and are reported: a wrong cap would be worse than none.

use std::collections::{HashMap, HashSet, VecDeque};

use spade::{ConstrainedDelaunayTriangulation, HasPosition, Point2, Triangulation};

use crate::mesh::{Triangle, TriangleSource, Vec3};
use crate::segment::Surface;

/// A cut farther than this from flat, as a share of its width, is not capped as is.
const MAX_BEND: f64 = 0.35;
/// Rounds of moving cuts onto planes; each one moves the cuts that do not touch.
const ROUNDS: usize = 4;
/// Planes tried for a cut, as shares of its radius from the plane that fits it.
const OFFSETS: [f64; 5] = [0.0, 0.15, -0.15, 0.3, -0.3];
/// How far from a cut its plane may change the surface, in radii of the cut.
const REACH: f64 = 1.5;
/// Label of a triangle cut through, replaced by its pieces.
pub const REMOVED: u16 = u16::MAX;
/// Origin of a piece of a triangle cut through.
const PIECE: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Caps {
    /// Per part: the triangles closing its cuts, and the pieces of the triangles cut
    /// through by moved cuts, 9 floats each.
    pub caps: Vec<(u16, Vec<f32>)>,
    /// When some cut was moved: the part of each triangle of the model, `REMOVED` for
    /// those cut through (their pieces come with the caps).
    pub labels: Option<Vec<u16>>,
    /// Cuts moved onto a plane.
    pub moved: usize,
    /// Cuts no plane could take, capped as they bend (least area).
    pub curved: usize,
    /// Pairs of parts whose shared cut could not be closed: their border branches or
    /// ends open (a hole in the model).
    pub open: Vec<(u16, u16)>,
}

/// Caps for the cuts between the parts of `src`, labelled one part per triangle.
pub fn caps(src: &dyn TriangleSource, labels: &[u16]) -> Caps {
    let mut tris: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(*t));
    if tris.is_empty() || labels.len() != tris.len() {
        return Caps::default();
    }
    let count = tris.len();
    let mut work = Work {
        origin: (0..count as u32).collect(),
        tris,
        labels: labels.to_vec(),
    };
    let mut moved = 0;
    let mut round = 0;
    loop {
        let surface = Surface::weld(&work.tris);
        let plan = plan(&surface, &work);
        round += 1;
        if plan.failing.is_empty() || round == ROUNDS {
            return finish(&work, &surface, plan, count, moved);
        }
        let mut touched = vec![false; work.tris.len()];
        let before = moved;
        for border in &plan.failing {
            if recut(&mut work, &surface, border, &mut touched) {
                moved += 1;
            }
        }
        if moved == before {
            return finish(&work, &surface, plan, count, moved);
        }
        work.compact();
    }
}

/// The model as being cut: triangles, their parts and where they came from.
struct Work {
    tris: Vec<Triangle>,
    labels: Vec<u16>,
    /// The model's triangle each one is, or `PIECE`.
    origin: Vec<u32>,
}

impl Work {
    fn push(&mut self, tri: Triangle, label: u16) {
        self.tris.push(tri);
        self.labels.push(label);
        self.origin.push(PIECE);
    }

    /// Drops the triangles cut through.
    fn compact(&mut self) {
        let keep: Vec<bool> = self.labels.iter().map(|&l| l != REMOVED).collect();
        let mut i = 0;
        self.tris.retain(|_| (keep[i], i += 1).0);
        i = 0;
        self.origin.retain(|_| (keep[i], i += 1).0);
        self.labels.retain(|&l| l != REMOVED);
    }
}

/// A closed loop of a part's border.
struct Border {
    part: u16,
    /// Welded corners in order.
    cycle: Vec<u32>,
    /// The part across each edge `cycle[i]`–`cycle[i + 1]`.
    across: Vec<u16>,
}

struct Plan {
    /// Cap triangles (welded corners) per part, facing out of it.
    caps: HashMap<u16, Vec<[u32; 3]>>,
    /// Loops that could not be capped as they are.
    failing: Vec<Border>,
    /// Pairs of parts whose border tangles (branches or ends open): never capped.
    tangled: Vec<(u16, u16)>,
}

/// Caps for every part's border as it is now, and the loops that need moving.
fn plan(surface: &Surface, work: &Work) -> Plan {
    let labels = &work.labels;
    let centre = centres(work);
    // The border edges of each part, with the part across.
    let mut edges: HashMap<u16, Vec<[u32; 2]>> = HashMap::new();
    let mut other: HashMap<(u16, u32, u32), u16> = HashMap::new();
    for &[u, v, a, b] in &surface.seams {
        let (la, lb) = (labels[a as usize], labels[b as usize]);
        if la != lb {
            for (part, across) in [(la, lb), (lb, la)] {
                edges.entry(part).or_default().push([u, v]);
                other.insert((part, u.min(v), u.max(v)), across);
            }
        }
    }
    let mut parts: Vec<u16> = edges.keys().copied().collect();
    parts.sort_unstable();

    let mut plan = Plan {
        caps: HashMap::new(),
        failing: Vec::new(),
        tangled: Vec::new(),
    };
    for part in parts {
        let Some(cycles) = trace_loops(&edges[&part], surface, labels, part) else {
            let mut across: Vec<u16> = edges[&part]
                .iter()
                .map(|&[u, v]| other[&(part, u.min(v), u.max(v))])
                .collect();
            across.sort_unstable();
            across.dedup();
            plan.tangled
                .extend(across.into_iter().map(|q| (part.min(q), part.max(q))));
            continue;
        };
        let borders: Vec<Border> = cycles
            .into_iter()
            .map(|cycle| {
                let across = (0..cycle.len())
                    .map(|i| {
                        let (u, v) = (cycle[i], cycle[(i + 1) % cycle.len()]);
                        other[&(part, u.min(v), u.max(v))]
                    })
                    .collect();
                Border { part, cycle, across }
            })
            .collect();
        // Loops along the same neighbours are tried together (a ring's two edges),
        // then one by one.
        let mut groups: Vec<(Vec<u16>, Vec<Border>)> = Vec::new();
        for border in borders {
            let mut key = border.across.clone();
            key.sort_unstable();
            key.dedup();
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, group)) => group.push(border),
                None => groups.push((key, vec![border])),
            }
        }
        let mut faces = Vec::new();
        let centre = centre[&part];
        for (_, group) in groups {
            let cycles: Vec<Vec<u32>> = group.iter().map(|b| b.cycle.clone()).collect();
            if let Some(cap) = fill(&cycles, &surface.points, MAX_BEND) {
                faces.extend(facing_out(cap, &surface.points, centre));
                continue;
            }
            for border in group {
                match fill_folded(&border, &surface.points) {
                    Some(cap) => faces.extend(facing_out(cap, &surface.points, centre)),
                    None => plan.failing.push(border),
                }
            }
        }
        if !faces.is_empty() {
            plan.caps.insert(part, faces);
        }
    }
    plan
}

/// The part's caps turned so that they face away from its centre.
fn facing_out(mut faces: Vec<[u32; 3]>, points: &[Vec3], centre: [f64; 3]) -> Vec<[u32; 3]> {
    let mid = cap_centre(&faces, points);
    let normal = cap_normal(&faces, points);
    let away = sub(mid, centre);
    if dot(normal, away) < 0.0 {
        for f in &mut faces {
            f.swap(1, 2);
        }
    }
    faces
}

/// A loop filled whole, or per neighbour when it runs along several: each stretch
/// closed by its chord, and the polygon of the junctions between them.
fn fill_folded(border: &Border, points: &[Vec3]) -> Option<Vec<[u32; 3]>> {
    if let Some(cap) = fill(std::slice::from_ref(&border.cycle), points, MAX_BEND) {
        return Some(cap);
    }
    let n = border.cycle.len();
    // Where the part across changes.
    let switches: Vec<usize> = (0..n)
        .filter(|&i| border.across[(i + n - 1) % n] != border.across[i])
        .collect();
    if switches.len() < 2 {
        return None;
    }
    let mut faces = Vec::new();
    for (k, &s) in switches.iter().enumerate() {
        let e = switches[(k + 1) % switches.len()];
        let len = (e + n - s) % n + 1;
        let stretch: Vec<u32> = (0..len).map(|i| border.cycle[(s + i) % n]).collect();
        if stretch.len() >= 3 {
            faces.extend(fill(&[stretch], points, MAX_BEND)?);
        }
    }
    if switches.len() >= 3 {
        let junctions: Vec<u32> = switches.iter().map(|&s| border.cycle[s]).collect();
        faces.extend(fill(&[junctions], points, MAX_BEND)?);
    }
    Some(faces)
}

/// Moves a loop of `border.part`'s border onto the plane that fits it. False when
/// no plane near it gives a clean new border, or the surface around it already
/// changed in this round.
fn recut(work: &mut Work, surface: &Surface, border: &Border, touched: &mut [bool]) -> bool {
    let at = |v: u32| surface.points[v as usize].map(f64::from);
    let part = border.part;
    let cycle = &border.cycle;
    let n = cycle.len() as f64;
    let mut c = [0f64; 3];
    for &v in cycle {
        c = add(c, at(v).map(|x| x / n));
    }
    let radius = cycle.iter().map(|&v| length(sub(at(v), c))).fold(0.0, f64::max);
    let perimeter: f64 = (0..cycle.len())
        .map(|i| length(sub(at(cycle[(i + 1) % cycle.len()]), at(cycle[i]))))
        .sum();
    let normal = newell(cycle.iter().map(|&v| at(v)));
    if radius <= 0.0 || length(normal) == 0.0 {
        return false;
    }
    let normal = normalize(normal);

    // The triangles near the cut, and which side of the plane the part is on.
    let mut zone: HashSet<u32> = HashSet::new();
    let mut queue: VecDeque<u32> = VecDeque::new();
    let mut lean = 0.0;
    for &v in cycle {
        for &t in &surface.around[v as usize] {
            let mid = triangle_centre(surface, t);
            let toward = dot(normal, sub(mid, c));
            lean += if work.labels[t as usize] == part {
                toward
            } else {
                -toward
            };
            if zone.insert(t) {
                queue.push_back(t);
            }
        }
    }
    if lean == 0.0 {
        return false;
    }
    let near = |t: u32| {
        surface.corners[t as usize]
            .iter()
            .all(|&v| length(sub(at(v), c)) <= REACH * radius)
    };
    while let Some(t) = queue.pop_front() {
        for &u in &surface.across[t as usize] {
            if !zone.contains(&u) && near(u) {
                zone.insert(u);
                queue.push_back(u);
            }
        }
    }
    if zone.iter().any(|&t| touched[t as usize]) {
        return false;
    }

    for offset in OFFSETS {
        let plane = Plane::new(surface, &zone, normal, c, offset * radius, lean > 0.0);
        let Some(section) = best_section(surface, &zone, &plane, c, radius, perimeter) else {
            continue;
        };
        if let Some(change) = repartition(surface, work, &zone, &plane, &section, border) {
            apply(work, surface, &plane, change, part);
            for &t in &zone {
                touched[t as usize] = true;
            }
            return true;
        }
    }
    false
}

/// Corners closer than this to a moved cut's plane, in mm, count as off it by this
/// much, so every corner has a side and every crossed edge a crossing.
const CLEARANCE: f64 = 1e-3;

/// The corner alone on its side of the plane.
fn lone(s: [bool; 3]) -> usize {
    (0..3)
        .find(|&i| s[i] != s[(i + 1) % 3] && s[i] != s[(i + 2) % 3])
        .unwrap_or(0)
}

/// The plane a cut is moved onto, over the surface near it.
struct Plane<'a> {
    surface: &'a Surface,
    normal: [f64; 3],
    centre: [f64; 3],
    shift: f64,
    /// Whether the part being cut lies on the positive side.
    side: bool,
    /// Corners of the zone nudged off the plane, and where to (for their side only).
    nudged: HashMap<u32, [f64; 3]>,
}

impl<'a> Plane<'a> {
    fn new(
        surface: &'a Surface,
        zone: &HashSet<u32>,
        normal: [f64; 3],
        centre: [f64; 3],
        shift: f64,
        side: bool,
    ) -> Plane<'a> {
        let mut plane = Plane {
            surface,
            normal,
            centre,
            shift,
            side,
            nudged: HashMap::new(),
        };
        let mut nudged = HashMap::new();
        for &t in zone {
            for v in surface.corners[t as usize] {
                let p = plane.point(v);
                let d = plane.distance(p);
                if d.abs() < CLEARANCE {
                    let to = if d >= 0.0 { CLEARANCE } else { -CLEARANCE };
                    nudged.insert(v, add(p, normal.map(|n| n * (to - d))));
                }
            }
        }
        plane.nudged = nudged;
        plane
    }

    fn point(&self, v: u32) -> [f64; 3] {
        self.nudged
            .get(&v)
            .copied()
            .unwrap_or_else(|| self.surface.points[v as usize].map(f64::from))
    }

    fn distance(&self, p: [f64; 3]) -> f64 {
        dot(self.normal, sub(p, self.centre)) - self.shift
    }

    /// Sides of a triangle's corners (true: positive).
    fn sides(&self, t: u32) -> [bool; 3] {
        self.surface.corners[t as usize].map(|v| self.distance(self.point(v)) >= 0.0)
    }

    /// Where the plane crosses a welded edge, the same point from either triangle.
    fn edge_point(&self, u: u32, v: u32) -> Vec3 {
        let (a, b) = (u.min(v), u.max(v));
        let (pa, pb) = (self.point(a), self.point(b));
        let (da, db) = (self.distance(pa), self.distance(pb));
        let t = da / (da - db);
        [0, 1, 2].map(|i| (pa[i] + (pb[i] - pa[i]) * t) as f32)
    }
}

fn crossed(s: [bool; 3]) -> bool {
    s[0] != s[1] || s[1] != s[2]
}

/// The closed loop of the plane's section near the cut that matches it best, as the
/// triangles it runs through.
fn best_section(
    surface: &Surface,
    zone: &HashSet<u32>,
    plane: &Plane,
    centre: [f64; 3],
    radius: f64,
    perimeter: f64,
) -> Option<Vec<u32>> {
    // The crossed triangles of the zone, met through the edges the plane crosses.
    let mut by_edge: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    let mut cut: Vec<u32> = zone
        .iter()
        .copied()
        .filter(|&t| crossed(plane.sides(t)))
        .collect();
    cut.sort_unstable();
    let crossed_edges = |t: u32| -> Vec<(u32, u32)> {
        let c = surface.corners[t as usize];
        let s = plane.sides(t);
        (0..3)
            .filter(|&k| s[k] != s[(k + 1) % 3])
            .map(|k| (c[k].min(c[(k + 1) % 3]), c[k].max(c[(k + 1) % 3])))
            .collect()
    };
    for &t in &cut {
        for e in crossed_edges(t) {
            by_edge.entry(e).or_default().push(t);
        }
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut best: Option<(f64, Vec<u32>)> = None;
    for &start in &cut {
        if seen.contains(&start) {
            continue;
        }
        // Walk from triangle to triangle through the crossed edges.
        let mut chain = vec![start];
        seen.insert(start);
        let mut edge = crossed_edges(start)[0];
        let mut at = start;
        let closed = loop {
            let edges = crossed_edges(at);
            let Some(&next_edge) = edges.iter().find(|&&e| e != edge) else {
                break false;
            };
            let Some(&next) = by_edge[&next_edge]
                .iter()
                .find(|&&u| u != at)
                .filter(|_| by_edge[&next_edge].len() == 2)
            else {
                break false;
            };
            if next == start {
                break true;
            }
            if !seen.insert(next) {
                break false;
            }
            chain.push(next);
            edge = next_edge;
            at = next;
        };
        if !closed || chain.len() < 3 {
            continue;
        }
        // Compared with the cut: where it sits and how long it is.
        let points: Vec<[f64; 3]> = chain
            .iter()
            .map(|&t| {
                let es = crossed_edges(t);
                let p = plane.edge_point(es[0].0, es[0].1);
                p.map(f64::from)
            })
            .collect();
        let k = points.len() as f64;
        let mid = points.iter().fold([0f64; 3], |s, p| add(s, p.map(|x| x / k)));
        let around: f64 = (0..points.len())
            .map(|i| length(sub(points[(i + 1) % points.len()], points[i])))
            .sum();
        let off = length(sub(mid, centre)) / radius;
        let ratio = around / perimeter;
        if off > 0.75 || !(0.2..=3.0).contains(&ratio) {
            continue;
        }
        let score = off + ratio.ln().abs();
        if best.as_ref().is_none_or(|(b, _)| score < *b) {
            best = Some((score, chain));
        }
    }
    best.map(|(_, chain)| chain)
}

/// What a moved cut changes.
struct Change {
    /// Triangles of other parts between the old and the new border: they join the part.
    gained: Vec<u32>,
    /// The part's triangles past the new border, and the part each one goes to.
    lost: HashMap<u32, u16>,
    /// The triangles the new border runs through, and the part their far side goes to.
    split: Vec<(u32, u16)>,
}

/// The parts on each side of the section, or None when it does not cleanly bound
/// what changes (what changes would reach out of the zone or touch another crossing).
fn repartition(
    surface: &Surface,
    work: &Work,
    zone: &HashSet<u32>,
    plane: &Plane,
    section: &[u32],
    border: &Border,
) -> Option<Change> {
    let part = border.part;
    let labels = &work.labels;
    let on: HashSet<u32> = section.iter().copied().collect();
    let side = |t: u32| {
        let s = plane.sides(t);
        (!crossed(s)).then_some(s[0])
    };
    // Flood from the section through the triangles on one side that `wrong` picks.
    let flood = |near: bool, wrong: &dyn Fn(u16) -> bool| -> Option<Vec<u32>> {
        let want = if near { plane.side } else { !plane.side };
        let mut found: HashSet<u32> = HashSet::new();
        let mut queue: VecDeque<u32> = VecDeque::new();
        let mut order = Vec::new();
        for &t in section {
            for &u in &surface.across[t as usize] {
                if !on.contains(&u)
                    && zone.contains(&u)
                    && side(u) == Some(want)
                    && wrong(labels[u as usize])
                    && found.insert(u)
                {
                    queue.push_back(u);
                }
            }
        }
        while let Some(u) = queue.pop_front() {
            order.push(u);
            for &w in &surface.across[u as usize] {
                if on.contains(&w) || found.contains(&w) {
                    continue;
                }
                if !zone.contains(&w) {
                    return None;
                }
                match side(w) {
                    Some(s) if s == want && wrong(labels[w as usize]) => {
                        found.insert(w);
                        queue.push_back(w);
                    }
                    _ => {}
                }
            }
        }
        Some(order)
    };
    let gained = flood(true, &|l| l != part)?;
    let lost_list = flood(false, &|l| l == part)?;

    // The part's triangles past the new border go to the nearest other part there.
    let gained_set: HashSet<u32> = gained.iter().copied().collect();
    let mut members: HashSet<u32> = lost_list.iter().copied().collect();
    members.extend(section.iter().copied().filter(|&t| labels[t as usize] == part));
    let mut to: HashMap<u32, u16> = HashMap::new();
    let mut queue: VecDeque<u32> = VecDeque::new();
    let mut sorted: Vec<u32> = members.iter().copied().collect();
    sorted.sort_unstable();
    for &t in &sorted {
        let found = surface.across[t as usize].iter().find_map(|&w| {
            let l = labels[w as usize];
            (l != part && l != REMOVED && !members.contains(&w) && !gained_set.contains(&w)).then_some(l)
        });
        if let Some(l) = found {
            to.insert(t, l);
            queue.push_back(t);
        }
    }
    while let Some(t) = queue.pop_front() {
        let l = to[&t];
        for &w in &surface.across[t as usize] {
            if members.contains(&w) && !to.contains_key(&w) {
                to.insert(w, l);
                queue.push_back(w);
            }
        }
    }
    // Cut off from every other part: the part most often across the old border.
    let fallback = most_common(&border.across);
    let lost = lost_list
        .iter()
        .map(|&t| (t, to.get(&t).copied().unwrap_or(fallback)))
        .collect();
    let split = section
        .iter()
        .map(|&t| {
            let l = labels[t as usize];
            (
                t,
                if l == part {
                    to.get(&t).copied().unwrap_or(fallback)
                } else {
                    l
                },
            )
        })
        .collect();
    Some(Change { gained, lost, split })
}

fn apply(work: &mut Work, surface: &Surface, plane: &Plane, change: Change, part: u16) {
    for t in change.gained {
        work.labels[t as usize] = part;
    }
    for (t, l) in change.lost {
        work.labels[t as usize] = l;
    }
    for (t, far) in change.split {
        let c = surface.corners[t as usize];
        let s = plane.sides(t);
        // The corner alone on its side, then the other two in the triangle's order.
        let i = lone(s);
        let (a, b, d) = (c[i], c[(i + 1) % 3], c[(i + 2) % 3]);
        // Corners where they are (the model's own triangles keep them there); only
        // the plane's sides see them nudged.
        let p = |v: u32| surface.points[v as usize];
        let (ab, ad) = (plane.edge_point(a, b), plane.edge_point(a, d));
        let label = |positive: bool| if positive == plane.side { part } else { far };
        for (piece, positive) in [
            ([p(a), ab, ad], s[i]),
            ([ab, p(b), p(d)], !s[i]),
            ([ab, p(d), ad], !s[i]),
        ] {
            // A crossing on top of a corner leaves a piece with no area: the new
            // border runs through the corner instead.
            if !flat(&piece) {
                work.push(piece, label(positive));
            }
        }
        work.labels[t as usize] = REMOVED;
    }
}

/// Whether two corners of a triangle weld into one (as `Surface::weld` rounds them).
fn flat(t: &Triangle) -> bool {
    let key = |v: Vec3| v.map(|c| (c as f64 * 1e4).round() as i64);
    let [a, b, c] = t.map(key);
    a == b || b == c || a == c
}

/// The caps and pieces per part, and the parts of the model's triangles if moved.
fn finish(work: &Work, surface: &Surface, plan: Plan, count: usize, moved: usize) -> Caps {
    let mut out: HashMap<u16, Vec<f32>> = HashMap::new();
    for (i, &o) in work.origin.iter().enumerate() {
        if o == PIECE {
            out.entry(work.labels[i])
                .or_default()
                .extend(work.tris[i].iter().flatten());
        }
    }
    for (part, faces) in &plan.caps {
        let list = out.entry(*part).or_default();
        for &v in faces.iter().flatten() {
            list.extend_from_slice(&surface.points[v as usize]);
        }
    }
    // The cuts no plane could take: capped as they bend, by the least area.
    let centre = centres(work);
    for border in &plan.failing {
        let list = out.entry(border.part).or_default();
        let cap = fill_minimal(&border.cycle, &surface.points);
        for &v in facing_out(cap, &surface.points, centre[&border.part])
            .iter()
            .flatten()
        {
            list.extend_from_slice(&surface.points[v as usize]);
        }
    }
    let curved = plan.failing.len();
    let mut caps: Vec<(u16, Vec<f32>)> = out.into_iter().collect();
    caps.sort_unstable_by_key(|(part, _)| *part);
    let labels = (moved > 0).then(|| {
        let mut labels = vec![REMOVED; count];
        for (i, &o) in work.origin.iter().enumerate() {
            if o != PIECE {
                labels[o as usize] = work.labels[i];
            }
        }
        labels
    });
    let mut open = plan.tangled;
    open.sort_unstable();
    open.dedup();
    Caps {
        caps,
        labels,
        moved,
        curved,
        open,
    }
}

/// Corners of a loop the least-area cap is worked out on; the rest are fanned in.
const MINIMAL_CORNERS: usize = 120;

/// A cap for a bent loop: the triangulation of the loop with the least area, the
/// way holes in meshes are usually filled. Across a loop that runs along a limb, it
/// spans the inside of the limb, where the cut belongs. Worked out on up to
/// `MINIMAL_CORNERS` corners spread along the loop; the stretches between them are
/// fanned from their first corner.
pub(crate) fn fill_minimal(cycle: &[u32], points: &[Vec3]) -> Vec<[u32; 3]> {
    let at = |v: u32| points[v as usize].map(f64::from);
    let n = cycle.len();
    // Corners spread evenly along the loop's length.
    let mut along = vec![0f64; n + 1];
    for i in 0..n {
        along[i + 1] = along[i] + length(sub(at(cycle[(i + 1) % n]), at(cycle[i])));
    }
    let keep: Vec<usize> = if n <= MINIMAL_CORNERS {
        (0..n).collect()
    } else {
        let mut keep: Vec<usize> = (0..MINIMAL_CORNERS)
            .map(|k| {
                let target = along[n] * k as f64 / MINIMAL_CORNERS as f64;
                along.partition_point(|&a| a < target).min(n - 1)
            })
            .collect();
        keep.dedup();
        keep
    };
    let m = keep.len();
    let mut faces = Vec::new();
    // The stretches between kept corners, fanned from their first corner.
    for k in 0..m {
        let (from, to) = (keep[k], if k + 1 < m { keep[k + 1] } else { keep[0] + n });
        for i in from + 1..to.saturating_sub(1) {
            faces.push([cycle[from], cycle[i % n], cycle[(i + 1) % n]]);
        }
    }
    if m < 3 {
        return faces;
    }
    // Least area over the kept polygon: best[i][j] spans corners i..=j.
    let corner = |i: usize| at(cycle[keep[i]]);
    let tri_area = |a: usize, b: usize, c: usize| {
        length(cross(sub(corner(b), corner(a)), sub(corner(c), corner(a)))) / 2.0
    };
    let mut best = vec![0f64; m * m];
    let mut split = vec![0usize; m * m];
    for gap in 2..m {
        for i in 0..m - gap {
            let j = i + gap;
            let (mut low, mut at_k) = (f64::INFINITY, i + 1);
            for k in i + 1..j {
                let a = best[i * m + k] + best[k * m + j] + tri_area(i, k, j);
                if a < low {
                    low = a;
                    at_k = k;
                }
            }
            best[i * m + j] = low;
            split[i * m + j] = at_k;
        }
    }
    let mut stack = vec![(0, m - 1)];
    while let Some((i, j)) = stack.pop() {
        if j < i + 2 {
            continue;
        }
        let k = split[i * m + j];
        faces.push([cycle[keep[i]], cycle[keep[k]], cycle[keep[j]]]);
        stack.push((i, k));
        stack.push((k, j));
    }
    faces
}

/// The surface centre of each part, to tell which side of a cap faces out of it.
fn centres(work: &Work) -> HashMap<u16, [f64; 3]> {
    let mut sums: HashMap<u16, [f64; 4]> = HashMap::new();
    for (tri, &label) in work.tris.iter().zip(&work.labels) {
        let area = area(tri);
        let c = sums.entry(label).or_default();
        for a in 0..3 {
            c[a] += area * (tri[0][a] + tri[1][a] + tri[2][a]) as f64 / 3.0;
        }
        c[3] += area;
    }
    sums.into_iter()
        .map(|(l, c)| (l, [0, 1, 2].map(|a| if c[3] > 0.0 { c[a] / c[3] } else { 0.0 })))
        .collect()
}

fn most_common(labels: &[u16]) -> u16 {
    let mut count: HashMap<u16, usize> = HashMap::new();
    for &l in labels {
        *count.entry(l).or_default() += 1;
    }
    count
        .into_iter()
        .max_by_key(|&(l, n)| (n, std::cmp::Reverse(l)))
        .map_or(0, |(l, _)| l)
}

fn triangle_centre(surface: &Surface, t: u32) -> [f64; 3] {
    let c = surface.corners[t as usize];
    let mut m = [0f64; 3];
    for v in c {
        m = add(m, surface.points[v as usize].map(|x| x as f64 / 3.0));
    }
    m
}

/// Newell's normal of a closed polygon: its area vector, defined even when bent.
fn newell(points: impl Iterator<Item = [f64; 3]>) -> [f64; 3] {
    let points: Vec<[f64; 3]> = points.collect();
    let mut normal = [0f64; 3];
    for (i, &p) in points.iter().enumerate() {
        let q = points[(i + 1) % points.len()];
        normal[0] += (p[1] - q[1]) * (p[2] + q[2]);
        normal[1] += (p[2] - q[2]) * (p[0] + q[0]);
        normal[2] += (p[0] - q[0]) * (p[1] + q[1]);
    }
    normal
}

/// The closed loops a part's border edges make. Where the border touches itself at
/// a corner (a pinch), each sector of the part around it pairs its two edges. None
/// when the border branches or ends open (a hole in the model).
fn trace_loops(edges: &[[u32; 2]], surface: &Surface, labels: &[u16], part: u16) -> Option<Vec<Vec<u32>>> {
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for &[u, v] in edges {
        next.entry(u).or_default().push(v);
        next.entry(v).or_default().push(u);
    }
    let mut turns: HashMap<u32, HashMap<u32, u32>> = HashMap::new();
    for (&v, n) in &next {
        if n.len() != 2 {
            turns.insert(v, pinch(surface, labels, part, v)?);
        }
    }
    let turn = |at: u32, from: u32| -> Option<u32> {
        match turns.get(&at) {
            Some(pairs) => pairs.get(&from).copied(),
            None => next[&at].iter().copied().find(|&w| w != from),
        }
    };
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut starts: Vec<(u32, u32)> = edges.iter().map(|&[u, v]| key(u, v)).collect();
    starts.sort_unstable();
    let mut used: HashSet<(u32, u32)> = HashSet::new();
    let mut loops = Vec::new();
    for (u, v) in starts {
        if !used.insert((u, v)) {
            continue;
        }
        let mut cycle = vec![u];
        let (mut prev, mut at) = (u, v);
        loop {
            let step = turn(at, prev)?;
            if at == u && step == v {
                break;
            }
            cycle.push(at);
            if !used.insert(key(at, step)) {
                return None;
            }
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

/// At a corner where a part's border touches itself, the edge each border edge
/// leads on to: going around the corner's fan of triangles, the two edges that
/// bound one run of the part's triangles pair up.
fn pinch(surface: &Surface, labels: &[u16], part: u16, v: u32) -> Option<HashMap<u32, u32>> {
    let fan = &surface.around[v as usize];
    // The two other corners of each triangle around v.
    let others = |t: u32| -> [u32; 2] {
        let c = surface.corners[t as usize];
        let k = c.iter().position(|&x| x == v).unwrap_or(0);
        [c[(k + 1) % 3], c[(k + 2) % 3]]
    };
    let mut by_corner: HashMap<u32, Vec<u32>> = HashMap::new();
    for &t in fan {
        for w in others(t) {
            by_corner.entry(w).or_default().push(t);
        }
    }
    if by_corner.values().any(|ts| ts.len() != 2) {
        return None;
    }
    // Around the fan: triangles in order and the edges between them.
    let mut order = vec![fan[0]];
    let mut between = Vec::new();
    let mut w = others(fan[0])[1];
    loop {
        let last = *order.last()?;
        let t = by_corner[&w].iter().copied().find(|&t| t != last)?;
        between.push(w);
        if t == fan[0] {
            break;
        }
        if order.len() > fan.len() {
            return None;
        }
        order.push(t);
        let [a, b] = others(t);
        w = if a == w { b } else { a };
    }
    if order.len() != fan.len() {
        return None;
    }
    // `between[i]` lies between `order[i]` and `order[i + 1]`.
    let n = order.len();
    let mine = |i: usize| labels[order[i % n] as usize] == part;
    let mut pairs = HashMap::new();
    let mut entering: Option<u32> = None;
    let mut first: Option<u32> = None;
    for (i, &edge) in between.iter().enumerate() {
        match (mine(i), mine(i + 1)) {
            (false, true) => entering = Some(edge),
            (true, false) => match entering.take() {
                Some(e) => {
                    pairs.insert(e, edge);
                    pairs.insert(edge, e);
                }
                None => first = Some(edge),
            },
            _ => {}
        }
    }
    // A run of the part across the fan's starting point.
    if let (Some(e), Some(f)) = (entering, first) {
        pairs.insert(e, f);
        pairs.insert(f, e);
    }
    Some(pairs)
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
fn fill(loops: &[Vec<u32>], points: &[Vec3], max_bend: f64) -> Option<Vec<[u32; 3]>> {
    let at = |v: u32| points[v as usize].map(f64::from);
    // The plane: Newell's normal of the longest loop, through the mean corner.
    let longest = loops.iter().max_by_key(|l| l.len())?;
    let normal = newell(longest.iter().map(|&v| at(v)));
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
    if width <= 0.0 || bend > max_bend * width {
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

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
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
    fn a_wavy_cut_is_moved_onto_a_plane_and_closed() {
        // Part 1 starts at a height that swings ±7.5 around the middle of a tube of
        // radius 10: far too bent to cap, so the cut moves onto a flat plane.
        let m = capsule(48, 16);
        let labels: Vec<u16> = m
            .positions
            .as_chunks::<9>()
            .0
            .iter()
            .map(|c| {
                let (x, y, z) = (
                    (c[0] + c[3] + c[6]) / 3.0,
                    (c[1] + c[4] + c[7]) / 3.0,
                    (c[2] + c[5] + c[8]) / 3.0,
                );
                u16::from(z > 8.0 + 7.5 * (2.0 * y.atan2(x)).sin())
            })
            .collect();
        let s = caps(&m, &labels);
        assert!(s.open.is_empty(), "{:?}", s.open);
        assert!(s.moved >= 1);
        let moved = s.labels.as_ref().expect("labels of the moved cut");
        assert_eq!(moved.len(), labels.len());
        assert!(moved.contains(&REMOVED));
        // Every part closed: each one, kept triangles plus pieces and caps, has no
        // edge left open.
        for part in [0u16, 1] {
            let mut tris: Vec<Triangle> = m
                .positions
                .as_chunks::<9>()
                .0
                .iter()
                .zip(moved)
                .filter(|(_, l)| **l == part)
                .map(|(c, _)| [[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]])
                .collect();
            let extra = &s.caps.iter().find(|(p, _)| *p == part).unwrap().1;
            tris.extend(
                extra
                    .as_chunks::<9>()
                    .0
                    .iter()
                    .map(|c| [[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]]),
            );
            let surface = Surface::weld(&tris);
            let mut uses: HashMap<(u32, u32), usize> = HashMap::new();
            for c in &surface.corners {
                for k in 0..3 {
                    let (a, b) = (c[k], c[(k + 1) % 3]);
                    if a != b {
                        *uses.entry((a.min(b), a.max(b))).or_default() += 1;
                    }
                }
            }
            let open = uses.values().filter(|&&n| n == 1).count();
            assert_eq!(open, 0, "part {part}");
        }
    }

    #[test]
    fn where_three_parts_meet_the_cap_folds() {
        // Bottom half part 0; the top half split down the middle into parts 1 and 2.
        let m = capsule(32, 8);
        let labels: Vec<u16> = m
            .positions
            .as_chunks::<9>()
            .0
            .iter()
            .map(|c| {
                let (x, z) = ((c[0] + c[3] + c[6]) / 3.0, (c[2] + c[5] + c[8]) / 3.0);
                if z < 4.0 {
                    0
                } else if x > 0.0 {
                    1
                } else {
                    2
                }
            })
            .collect();
        let s = caps(&m, &labels);
        assert!(s.open.is_empty(), "{:?}", s.open);
        // Folded, not moved: the parts stay as painted.
        assert_eq!(s.moved, 0);
        assert!(s.labels.is_none());
        assert_eq!(s.caps.len(), 3);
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
        let cap = fill(&loops, &points, MAX_BEND).unwrap();
        let area: f64 = cap
            .iter()
            .map(|&[a, b, c]| area(&[points[a as usize], points[b as usize], points[c as usize]]))
            .sum();
        // 32-gon of radius 10 minus 16-gon of radius 4.
        assert!((area - (312.1 - 48.98)).abs() < 1.0, "{area}");
    }
}
