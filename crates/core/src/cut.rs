//! Cutting a model into pieces with planes, to print it in parts (the Cut mode of
//! the Segment action), with a pin on one face of each cut and a socket on the
//! other so the pieces line up when glued (or a hole on both faces for a magnet).
//!
//! A cut is a plane and a disc on it: only the loops of the section that lie whole
//! inside the disc are cut, so a plane across an arm does not also cut the other
//! arm. The triangles crossing the plane are split along it, the loops are traced
//! from the edges left on it, and the surface falls apart at the chosen loops into
//! pieces. Loops nested in one another (a hollow model's wall and its cavity) make a
//! ring-shaped face. A face that leaves both sides joined (a ring cut once) is not
//! cut. Shells that touch no chosen loop (a cavity, a separate eye) stay with the
//! piece they lie in, or the nearest one.
//!
//! Each face is closed on both sides with a constrained Delaunay triangulation of
//! its loops (spade), the connector's outline among them: a pin stands on the
//! outline of one side (walls, a chamfered tip) and the other gets a socket, the
//! outline widened by the clearance, as deep as the pin plus the clearance. A
//! connector goes where it is asked to if that is on the face, or else where the
//! face has the most room around it (the pole of inaccessibility of its loops); a
//! pair goes as far apart as the face allows, or one alone without room for two.
//! Too big for the face, or too long for the depth of the piece it goes into, it is
//! made smaller, or left out when it would be tiny.
//! With a gap, each side is trimmed back by half of it before it is closed.

use std::collections::{HashMap, HashSet};

use spade::{ConstrainedDelaunayTriangulation, HasPosition, Point2, Triangulation};

use crate::mesh::{Triangle, Vec3};
use crate::thickness::{Tree, crossing};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    None,
    Round,
    /// Square, so the pieces cannot turn on it.
    Square,
    /// A round hole on both faces, for a magnet.
    Magnet,
}

/// Which piece of a cut gets the pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinSide {
    /// The smaller one: the larger piece has more depth for the socket.
    Smaller,
    /// The piece the plane's normal points to.
    Front,
    Back,
}

#[derive(Debug, Clone, Copy)]
pub struct Connector {
    pub shape: Shape,
    /// Width of the pin or of the magnet, mm.
    pub diameter: f32,
    /// How far the pin goes into the other piece, or how thick the magnet is, mm.
    pub length: f32,
    pub side: PinSide,
    /// Two connectors on each face, as far apart as it allows, so the pieces
    /// cannot turn on them; one where there is no room for two.
    pub pair: bool,
    /// Where on its face the (first) connector goes, projected onto the plane;
    /// the face's widest point when None or not on that face.
    pub at: Option<Vec3>,
}

#[derive(Debug, Clone, Copy)]
pub struct Cut {
    pub origin: Vec3,
    pub normal: Vec3,
    /// Only the loops of the section within this distance of `origin` are cut.
    pub radius: f32,
    pub connector: Connector,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Fit {
    /// Room around a pin in its socket and a magnet in its hole, mm.
    pub clearance: f32,
    /// Taken off between the two faces of a cut, mm.
    pub gap: f32,
}

/// What a cut did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Faces made, each between two pieces.
    pub faces: usize,
    /// Connectors made, those made smaller or shorter to fit, and those left out.
    pub connectors: usize,
    pub shrunk: usize,
    pub skipped: usize,
}

pub struct Pieces {
    pub pieces: Vec<Vec<Triangle>>,
    /// In the order of the cuts.
    pub cuts: Vec<Outcome>,
}

/// Wall kept around a socket and past its end, mm.
const MARGIN: f64 = 0.8;
/// Smallest pin radius and length worth making, mm.
const MIN_PIN: f64 = 0.6;
const MIN_LENGTH: f64 = 1.0;
/// Chamfer on the tip of a pin, at most, mm.
const CHAMFER: f64 = 0.4;
/// Side of the polygon a round pin is drawn with, mm.
const SEGMENT: f64 = 0.4;

/// Cuts `tris` (mm) with each cut in turn; a cut divides every piece it crosses.
pub fn cut(tris: Vec<Triangle>, cuts: &[Cut], fit: Fit) -> Pieces {
    let mut pieces = vec![tris];
    let mut outcomes = Vec::with_capacity(cuts.len());
    for c in cuts {
        let mut outcome = Outcome::default();
        let normal = c.normal.map(f64::from);
        let length = dot(normal, normal).sqrt();
        if !(length > 0.0 && length.is_finite() && c.radius > 0.0) {
            outcomes.push(outcome);
            continue;
        }
        let plane = Plane::new(c.origin.map(f64::from), scale(normal, 1.0 / length));
        let mut next = Vec::with_capacity(pieces.len() + 1);
        for piece in pieces {
            match divide_nudged(&piece, &plane, c.radius as f64) {
                Some((plane, divided)) => next.extend(close(divided, &plane, c, fit, &mut outcome)),
                None => next.push(piece),
            }
        }
        pieces = next;
        outcomes.push(outcome);
    }
    Pieces {
        pieces,
        cuts: outcomes,
    }
}

/// Volume of a closed piece, mm³.
pub fn volume(tris: &[Triangle]) -> f64 {
    signed_volume(tris, [0.0; 3]).abs()
}

type D3 = [f64; 3];

#[derive(Debug, Clone, Copy)]
struct Plane {
    o: D3,
    n: D3,
    /// A basis on the plane.
    u: D3,
    w: D3,
}

impl Plane {
    fn new(o: D3, n: D3) -> Plane {
        let helper = if n[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let u = normalize(cross(n, helper));
        Plane {
            o,
            n,
            u,
            w: cross(n, u),
        }
    }

    /// The same plane moved along its normal; points keep their place on it.
    fn shifted(&self, by: f64) -> Plane {
        Plane {
            o: add(self.o, scale(self.n, by)),
            ..*self
        }
    }

    fn height(&self, p: D3) -> f64 {
        dot(sub(p, self.o), self.n)
    }

    fn flat(&self, p: D3) -> [f64; 2] {
        let d = sub(p, self.o);
        [dot(d, self.u), dot(d, self.w)]
    }

    fn point(&self, q: [f64; 2]) -> D3 {
        add(self.o, add(scale(self.u, q[0]), scale(self.w, q[1])))
    }
}

/// The loops one side of a face is closed along, and the plane they lie on.
type Side = (Vec<Vec<Vec3>>, Plane);

/// The piece cut through by the plane, apart at the chosen loops.
struct Divided {
    /// Each a solid once its faces are closed.
    groups: Vec<Vec<Triangle>>,
    faces: Vec<Face>,
}

/// One face of the cut: its loops (the first the outer one) and the groups in front
/// of the plane (where its normal points) and behind it.
struct Face {
    loops: Vec<Vec<Vec3>>,
    front: usize,
    back: usize,
}

/// A triangle of the piece lies on the plane: the plane is moved a hair and tried again.
struct Coplanar;

fn divide_nudged(tris: &[Triangle], plane: &Plane, radius: f64) -> Option<(Plane, Divided)> {
    let size = extent(tris);
    let mut plane = *plane;
    for k in 1..=4 {
        match divide(tris, &plane, radius, size) {
            Ok(divided) => return divided.map(|d| (plane, d)),
            Err(Coplanar) => plane = plane.shifted(size * 1e-5 * k as f64),
        }
    }
    None
}

/// A closed loop of the section, by welded corner, with its section edges.
struct Loop {
    cycle: Vec<u32>,
    edges: Vec<usize>,
}

fn divide(tris: &[Triangle], plane: &Plane, radius: f64, size: f64) -> Result<Option<Divided>, Coplanar> {
    // Corners this close to the plane are on it.
    let eps = (size * 1e-7).max(1e-9);
    let (mut ahead, mut behind) = (false, false);
    for v in tris.iter().flatten() {
        let h = plane.height(v.map(f64::from));
        ahead |= h > eps;
        behind |= h < -eps;
    }
    if !(ahead && behind) {
        return Ok(None);
    }

    // The triangles split along the plane: corners, which of them lie on it, in front.
    let mut parts: Vec<(Triangle, [bool; 3], bool)> = Vec::with_capacity(tris.len() + tris.len() / 8);
    for t in tris {
        let p = t.map(|v| v.map(f64::from));
        let h = p.map(|v| plane.height(v));
        let s = h.map(|h| {
            if h > eps {
                1i8
            } else if h < -eps {
                -1
            } else {
                0
            }
        });
        let corner = |i: usize| -> Vec3 {
            if s[i] == 0 {
                sub(p[i], scale(plane.n, h[i])).map(|c| c as f32)
            } else {
                t[i]
            }
        };
        let (front, back) = (s.contains(&1), s.contains(&-1));
        if !front && !back {
            return Err(Coplanar);
        }
        if !front || !back {
            parts.push(([corner(0), corner(1), corner(2)], s.map(|x| x == 0), front));
            continue;
        }
        if let Some(k) = (0..3).find(|&k| s[k] == 0) {
            let (i, j) = ((k + 1) % 3, (k + 2) % 3);
            let x = edge_crossing(t[i], t[j], plane);
            let ck = corner(k);
            parts.push(([ck, t[i], x], [true, false, true], s[i] > 0));
            parts.push(([ck, x, t[j]], [true, true, false], s[j] > 0));
        } else {
            let k = (0..3)
                .find(|&k| s[k] != s[(k + 1) % 3] && s[k] != s[(k + 2) % 3])
                .unwrap_or(0);
            let (i, j) = ((k + 1) % 3, (k + 2) % 3);
            let (xi, xj) = (edge_crossing(t[k], t[i], plane), edge_crossing(t[j], t[k], plane));
            parts.push(([t[k], xi, xj], [false, true, true], s[k] > 0));
            parts.push(([xi, t[i], t[j]], [true, false, false], s[i] > 0));
            parts.push(([xi, t[j], xj], [true, false, true], s[i] > 0));
        }
    }

    // Welded by exact position: the crossings of a shared edge are worked out alike.
    let mut ids: HashMap<[u32; 3], u32> = HashMap::with_capacity(parts.len());
    let mut points: Vec<Vec3> = Vec::new();
    let mut on: Vec<bool> = Vec::new();
    let faces: Vec<[u32; 3]> = parts
        .iter()
        .map(|(t, flat, _)| {
            [0, 1, 2].map(|c| {
                let id = *ids.entry(t[c].map(f32::to_bits)).or_insert_with(|| {
                    points.push(t[c]);
                    on.push(false);
                    points.len() as u32 - 1
                });
                on[id as usize] |= flat[c];
                id
            })
        })
        .collect();
    // Each edge's first two triangles and how many use it.
    let mut edges: HashMap<(u32, u32), (u32, u32, u32)> = HashMap::with_capacity(faces.len() * 3 / 2);
    for (t, f) in faces.iter().enumerate() {
        for c in 0..3 {
            let (a, b) = (f[c], f[(c + 1) % 3]);
            if a == b {
                continue;
            }
            let e = edges
                .entry((a.min(b), a.max(b)))
                .or_insert((t as u32, u32::MAX, 0));
            if e.2 == 1 {
                e.1 = t as u32;
            }
            e.2 += 1;
        }
    }
    // Edges of the section: on the plane, between a triangle in front and one behind
    // (the triangle in front first).
    let mut section: Vec<((u32, u32), u32, u32)> = Vec::new();
    for (&(a, b), &(t0, t1, count)) in &edges {
        if count == 2 && on[a as usize] && on[b as usize] {
            let (f0, f1) = (parts[t0 as usize].2, parts[t1 as usize].2);
            if f0 != f1 {
                section.push(((a, b), if f0 { t0 } else { t1 }, if f0 { t1 } else { t0 }));
            }
        }
    }
    let loops = trace(&section);
    if loops.is_empty() {
        return Ok(None);
    }
    let at = |v: u32| points[v as usize].map(f64::from);
    let flat: Vec<Vec<[f64; 2]>> = loops
        .iter()
        .map(|l| l.cycle.iter().map(|&v| plane.flat(at(v))).collect())
        .collect();
    let mut chosen: Vec<bool> = loops
        .iter()
        .map(|l| l.cycle.iter().all(|&v| length(sub(at(v), plane.o)) <= radius))
        .collect();

    // Apart at the chosen loops; a face that leaves its two sides joined is dropped.
    let (uf, regions) = loop {
        let picked: Vec<usize> = (0..loops.len()).filter(|&i| chosen[i]).collect();
        if picked.is_empty() {
            return Ok(None);
        }
        let regions = nest(&picked, &flat);
        let barrier: HashSet<(u32, u32)> = picked
            .iter()
            .flat_map(|&l| loops[l].edges.iter().map(|&e| section[e].0))
            .collect();
        let mut uf = UnionFind::new(faces.len());
        for (key, &(t0, t1, count)) in &edges {
            if count >= 2 && !barrier.contains(key) {
                uf.union(t0 as usize, t1 as usize);
            }
        }
        // The two sides of a face are each one solid with the cap that closes them.
        let sides = |region: &[usize], front: bool| -> Vec<usize> {
            region
                .iter()
                .flat_map(|&l| loops[l].edges.iter())
                .map(|&e| if front { section[e].1 } else { section[e].2 } as usize)
                .collect()
        };
        for region in &regions {
            for front in [true, false] {
                let tris = sides(region, front);
                for w in tris.windows(2) {
                    uf.union(w[0], w[1]);
                }
            }
        }
        let mut dropped = false;
        for region in &regions {
            let (f, b) = (sides(region, true)[0], sides(region, false)[0]);
            if uf.find(f) == uf.find(b) {
                for &l in region {
                    chosen[l] = false;
                }
                dropped = true;
            }
        }
        if !dropped {
            let regions: Vec<(Vec<usize>, usize, usize)> = regions
                .into_iter()
                .map(|r| {
                    let (f, b) = (sides(&r, true)[0], sides(&r, false)[0]);
                    (r, f, b)
                })
                .collect();
            break (uf, regions);
        }
    };
    let mut uf = uf;
    let roots: Vec<usize> = (0..faces.len()).map(|t| uf.find(t)).collect();
    let touched: HashSet<usize> = regions
        .iter()
        .flat_map(|(_, f, b)| [roots[*f], roots[*b]])
        .collect();

    // Shells the cut does not reach go with the piece they lie in, or the nearest.
    let mut home: HashMap<usize, usize> = HashMap::new();
    let loose: HashSet<usize> = roots.iter().copied().filter(|r| !touched.contains(r)).collect();
    if !loose.is_empty() {
        let soup: Vec<[D3; 3]> = parts
            .iter()
            .map(|(t, _, _)| t.map(|v| v.map(f64::from)))
            .collect();
        let tree = Tree::of(&soup);
        let mut centres: HashMap<usize, [f64; 4]> = HashMap::new();
        for (t, tri) in soup.iter().enumerate() {
            if touched.contains(&roots[t]) {
                let a = length(cross(sub(tri[1], tri[0]), sub(tri[2], tri[0])));
                let c = centres.entry(roots[t]).or_default();
                for k in 0..3 {
                    c[k] += a * (tri[0][k] + tri[1][k] + tri[2][k]) / 3.0;
                }
                c[3] += a;
            }
        }
        let mut first: HashMap<usize, usize> = HashMap::new();
        for (t, &r) in roots.iter().enumerate() {
            if loose.contains(&r) {
                first.entry(r).or_insert(t);
            }
        }
        for (&shell, &t) in &first {
            let tri = soup[t];
            let from = scale(add(add(tri[0], tri[1]), tri[2]), 1.0 / 3.0);
            // Away from the plane, so the faces not closed yet do not count.
            let d = if plane.height(from) >= 0.0 {
                plane.n
            } else {
                scale(plane.n, -1.0)
            };
            let mut hits: HashMap<usize, Vec<f64>> = HashMap::new();
            tree.walk(from, d, t, f64::INFINITY, |h, i| {
                if touched.contains(&roots[i]) {
                    hits.entry(roots[i]).or_default().push(h);
                }
                f64::INFINITY
            });
            let inside = hits
                .into_iter()
                .filter_map(|(r, mut hs)| {
                    hs.sort_by(f64::total_cmp);
                    let crossings = hs.windows(2).filter(|w| w[1] - w[0] > eps).count() + 1;
                    (crossings % 2 == 1).then_some((r, hs[0]))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let to = inside.map(|(r, _)| r).or_else(|| {
                centres
                    .iter()
                    .filter(|(_, c)| c[3] > 0.0)
                    .min_by(|(_, a), (_, b)| {
                        let da = length(sub(scale([a[0], a[1], a[2]], 1.0 / a[3]), from));
                        let db = length(sub(scale([b[0], b[1], b[2]], 1.0 / b[3]), from));
                        da.total_cmp(&db)
                    })
                    .map(|(&r, _)| r)
            });
            if let Some(to) = to {
                home.insert(shell, to);
            }
        }
    }

    let mut group_of: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Vec<Triangle>> = Vec::new();
    for (t, &r) in roots.iter().enumerate() {
        let r = home.get(&r).copied().unwrap_or(r);
        let g = *group_of.entry(r).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(parts[t].0);
    }
    let faces = regions
        .into_iter()
        .map(|(region, f, b)| Face {
            loops: region
                .iter()
                .map(|&l| loops[l].cycle.iter().map(|&v| points[v as usize]).collect())
                .collect(),
            front: group_of[&roots[f]],
            back: group_of[&roots[b]],
        })
        .collect();
    Ok(Some(Divided { groups, faces }))
}

/// Where the edge from `a` to `b` crosses the plane, worked out from the same end
/// whichever way the edge is given, so both triangles along it agree to the bit.
fn edge_crossing(a: Vec3, b: Vec3, plane: &Plane) -> Vec3 {
    let (p, q) = if a.map(f32::to_bits) <= b.map(f32::to_bits) {
        (a, b)
    } else {
        (b, a)
    };
    let (p, q) = (p.map(f64::from), q.map(f64::from));
    let (hp, hq) = (plane.height(p), plane.height(q));
    let t = hp / (hp - hq);
    add(p, scale(sub(q, p), t)).map(|c| c as f32)
}

/// Closed loops of the section edges; loops through a corner where the section
/// branches are left out.
fn trace(section: &[((u32, u32), u32, u32)]) -> Vec<Loop> {
    let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
    for (e, &((a, b), _, _)) in section.iter().enumerate() {
        around.entry(a).or_default().push(e);
        around.entry(b).or_default().push(e);
    }
    let mut used = vec![false; section.len()];
    let mut loops = Vec::new();
    for start in 0..section.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let (a, b) = section[start].0;
        let (mut cycle, mut edges) = (vec![a], vec![start]);
        let (mut here, mut came) = (b, start);
        let mut ok = around[&a].len() == 2;
        while here != a {
            let next = &around[&here];
            if next.len() != 2 {
                ok = false;
                break;
            }
            let e = if next[0] == came { next[1] } else { next[0] };
            if used[e] {
                ok = false;
                break;
            }
            used[e] = true;
            cycle.push(here);
            edges.push(e);
            let (x, y) = section[e].0;
            here = if x == here { y } else { x };
            came = e;
        }
        if ok && cycle.len() >= 3 {
            loops.push(Loop { cycle, edges });
        }
    }
    loops
}

/// The faces the loops `picked` make: an outer loop (inside an even number of the
/// others) and the loops right inside it, its holes.
fn nest(picked: &[usize], flat: &[Vec<[f64; 2]>]) -> Vec<Vec<usize>> {
    let inside = |a: usize, b: usize| contains(&flat[b], flat[a][0]);
    let depth: HashMap<usize, usize> = picked
        .iter()
        .map(|&a| (a, picked.iter().filter(|&&b| b != a && inside(a, b)).count()))
        .collect();
    let mut faces: Vec<Vec<usize>> = Vec::new();
    let mut index: HashMap<usize, usize> = HashMap::new();
    for &a in picked {
        if depth[&a].is_multiple_of(2) {
            index.insert(a, faces.len());
            faces.push(vec![a]);
        }
    }
    for &a in picked {
        let d = depth[&a];
        if d % 2 == 1
            && let Some(&parent) = picked
                .iter()
                .find(|&&b| b != a && depth[&b] + 1 == d && inside(a, b))
        {
            faces[index[&parent]].push(a);
        }
    }
    faces
}

/// Trims each side of the faces back by half the gap, then closes every face (with
/// its connector) and hands back the pieces.
fn close(mut d: Divided, plane: &Plane, cut: &Cut, fit: Fit, outcome: &mut Outcome) -> Vec<Vec<Triangle>> {
    let gap = (fit.gap.max(0.0)) as f64;
    // Per face, the loops each side (front, back) is closed along and its plane.
    let mut sides: Vec<[Side; 2]> = d
        .faces
        .iter()
        .map(|f| [(f.loops.clone(), *plane), (f.loops.clone(), *plane)])
        .collect();
    if gap > 0.0 {
        trim(&mut d, plane, cut.radius as f64, gap, &mut sides);
    }
    outcome.faces += d.faces.len();
    for (k, face) in d.faces.iter().enumerate() {
        connect(
            &mut d.groups,
            face,
            &sides[k],
            plane,
            &cut.connector,
            fit,
            outcome,
        );
    }
    d.groups
}

/// Cuts each group again half the gap away from the plane, dropping the slice in
/// between; its faces are then closed along the loops of that second cut.
fn trim(d: &mut Divided, plane: &Plane, radius: f64, gap: f64, sides: &mut [[Side; 2]]) {
    for g in 0..d.groups.len() {
        let front: Vec<usize> = (0..d.faces.len()).filter(|&k| d.faces[k].front == g).collect();
        let back: Vec<usize> = (0..d.faces.len()).filter(|&k| d.faces[k].back == g).collect();
        // A group on both sides of the plane at once keeps its faces where they are.
        if front.is_empty() == back.is_empty() {
            continue;
        }
        let is_front = !front.is_empty();
        let mine = if is_front { front } else { back };
        let by = if is_front { gap / 2.0 } else { -gap / 2.0 };
        let shifted = plane.shifted(by);
        let size = extent(&d.groups[g]);
        let eps = (size * 1e-6).max(1e-6);
        let Ok(Some(again)) = divide(&d.groups[g], &shifted, radius, size) else {
            continue;
        };
        let sliver: Vec<bool> = again
            .groups
            .iter()
            .map(|tris| {
                tris.iter().flatten().all(|v| {
                    let h = plane.height(v.map(f64::from));
                    if is_front { h <= by + eps } else { h >= by - eps }
                })
            })
            .collect();
        if sliver.iter().all(|&s| s) || !sliver.iter().any(|&s| s) {
            continue;
        }
        // The faces between what is kept and the slice, each to the face it trims.
        let mut moved: Vec<Vec<Vec<Vec3>>> = vec![Vec::new(); mine.len()];
        let mut lost = false;
        for f in &again.faces {
            let kept = if is_front { f.front } else { f.back };
            let cut_off = if is_front { f.back } else { f.front };
            if sliver[kept] || !sliver[cut_off] {
                continue;
            }
            // The face it lies on (or, on a straight side, right along the edge of).
            let probe = plane.flat(f.loops[0][0].map(f64::from));
            let reach = |k: usize| {
                let polygons: Vec<Vec<[f64; 2]>> = d.faces[k]
                    .loops
                    .iter()
                    .map(|l| l.iter().map(|v| plane.flat(v.map(f64::from))).collect())
                    .collect();
                room(&polygons, probe)
            };
            let to = (0..mine.len())
                .map(|i| (i, reach(mine[i])))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|&(_, r)| r > -gap);
            match to {
                Some((i, _)) => moved[i].extend(f.loops.iter().cloned()),
                None => lost = true,
            }
        }
        if lost || moved.iter().any(|m| m.is_empty()) {
            continue;
        }
        d.groups[g] = again
            .groups
            .into_iter()
            .zip(&sliver)
            .filter(|(_, s)| !**s)
            .flat_map(|(t, _)| t)
            .collect();
        for (i, &k) in mine.iter().enumerate() {
            sides[k][if is_front { 0 } else { 1 }] = (std::mem::take(&mut moved[i]), shifted);
        }
    }
}

/// An outline on a face and what stands on it or goes into the piece through it.
struct Fitting {
    outline: Vec<Vec3>,
    tube: Vec<Triangle>,
}

/// Closes the face on both sides, with its connector if there is room for one.
fn connect(
    groups: &mut [Vec<Triangle>],
    face: &Face,
    sides: &[Side; 2],
    plane: &Plane,
    connector: &Connector,
    fit: Fit,
    outcome: &mut Outcome,
) {
    let mut fittings: [Vec<Fitting>; 2] = [Vec::new(), Vec::new()];
    if connector.shape != Shape::None {
        match fittings_for(groups, face, sides, plane, connector, fit) {
            Some((made, shrunk)) => {
                fittings = made;
                outcome.connectors += fittings[0].len();
                outcome.shrunk += usize::from(shrunk);
            }
            None => outcome.skipped += 1,
        }
    }
    let made = fittings[0].len();
    let mut closed: [Vec<Triangle>; 2] = [Vec::new(), Vec::new()];
    let mut failed = false;
    for side in 0..2 {
        // The front piece's face looks back along the normal.
        let want = if side == 0 { scale(plane.n, -1.0) } else { plane.n };
        let (loops, at) = &sides[side];
        let holes: Vec<&[Vec3]> = fittings[side].iter().map(|f| f.outline.as_slice()).collect();
        match cap(loops, &holes, at, want) {
            Some(tris) => closed[side] = tris,
            None => failed = true,
        }
    }
    if failed && made > 0 {
        // No clean cap with the outlines: closed without the connectors.
        fittings = [Vec::new(), Vec::new()];
        outcome.connectors -= made;
        outcome.skipped += 1;
        for side in 0..2 {
            let want = if side == 0 { scale(plane.n, -1.0) } else { plane.n };
            let (loops, at) = &sides[side];
            closed[side] = cap(loops, &[], at, want).unwrap_or_else(|| fan_caps(loops, want));
        }
    } else if failed {
        for side in 0..2 {
            if closed[side].is_empty() {
                let want = if side == 0 { scale(plane.n, -1.0) } else { plane.n };
                closed[side] = fan_caps(&sides[side].0, want);
            }
        }
    }
    for (side, group) in [face.front, face.back].into_iter().enumerate() {
        groups[group].append(&mut closed[side]);
        for f in std::mem::take(&mut fittings[side]) {
            groups[group].extend(f.tube);
        }
    }
}

/// The pins and sockets (or the magnet holes) of a face, front side first, and
/// whether they had to be made smaller or fewer; None when there is no room for one.
fn fittings_for(
    groups: &[Vec<Triangle>],
    face: &Face,
    sides: &[Side; 2],
    plane: &Plane,
    connector: &Connector,
    fit: Fit,
) -> Option<([Vec<Fitting>; 2], bool)> {
    let flat_of = |loops: &[Vec<Vec3>]| -> Vec<Vec<[f64; 2]>> {
        loops
            .iter()
            .map(|l| l.iter().map(|v| plane.flat(v.map(f64::from))).collect())
            .collect()
    };
    let sets = [flat_of(&face.loops), flat_of(&sides[0].0), flat_of(&sides[1].0)];
    let room_at = |p: [f64; 2]| sets.iter().map(|s| room(s, p)).fold(f64::INFINITY, f64::min);
    let (widest, _) = pole(&sets[0])?;
    let chosen = connector
        .at
        .map(|a| plane.flat(a.map(f64::from)))
        .filter(|&p| room_at(p) > 0.0);
    let first = chosen.unwrap_or(widest);
    let clearance = fit.clearance.max(0.0) as f64;
    let square = connector.shape == Shape::Square;
    // How far the outline reaches from its centre, per unit of half width.
    let widen = if square { std::f64::consts::SQRT_2 } else { 1.0 };
    let mut half = connector.diameter.max(0.0) as f64 / 2.0;
    let mut shrunk = false;
    let mut centres = vec![first];
    if connector.pair {
        match pair(
            &room_at,
            &sets[0],
            first,
            chosen.is_some(),
            (half + clearance) * widen,
        ) {
            Some(two) => centres = two,
            None => shrunk = true,
        }
    }
    if centres.len() == 1 {
        let room = room_at(first);
        if (half + clearance) * widen + MARGIN > room {
            half = (room - MARGIN) / widen - clearance;
            shrunk = true;
        }
    }
    if half < MIN_PIN {
        return None;
    }
    let mut length = connector.length.max(0.0) as f64;
    let reach = (half + clearance) * widen;
    // The least depth under any of the outlines.
    let least = |group: usize, side: usize, into: D3| -> f64 {
        centres
            .iter()
            .map(|&c| depth(&groups[group], &sides[side].1, c, reach, into))
            .fold(f64::INFINITY, f64::min)
    };
    let mut made: [Vec<Fitting>; 2] = [Vec::new(), Vec::new()];

    if connector.shape == Shape::Magnet {
        let into = [plane.n, scale(plane.n, -1.0)];
        let most = least(face.front, 0, into[0]).min(least(face.back, 1, into[1])) - MARGIN - clearance;
        if length > most {
            length = most;
            shrunk = true;
        }
        if length < MIN_LENGTH {
            return None;
        }
        for side in 0..2 {
            for &c in &centres {
                made[side].push(socket(
                    &sides[side].1,
                    c,
                    half + clearance,
                    square,
                    length + clearance,
                    into[side],
                ));
            }
        }
        return Some((made, shrunk));
    }

    let pin_front = match connector.side {
        PinSide::Front => true,
        PinSide::Back => false,
        PinSide::Smaller => {
            signed_volume(&groups[face.front], plane.o).abs()
                <= signed_volume(&groups[face.back], plane.o).abs()
        }
    };
    let (pin_side, socket_side) = if pin_front { (0, 1) } else { (1, 0) };
    let socket_group = if pin_front { face.back } else { face.front };
    // From the pin's piece into the socket's.
    let into = if pin_front { scale(plane.n, -1.0) } else { plane.n };
    let available = least(socket_group, socket_side, into);
    if length + clearance + MARGIN > available {
        length = available - MARGIN - clearance;
        shrunk = true;
    }
    if length < MIN_LENGTH {
        return None;
    }
    let between = (sides[socket_side].1.height(sides[pin_side].1.o)).abs();
    for &c in &centres {
        made[pin_side].push(pin(&sides[pin_side].1, c, half, square, length + between, into));
        made[socket_side].push(socket(
            &sides[socket_side].1,
            c,
            half + clearance,
            square,
            length + clearance,
            into,
        ));
    }
    Some((made, shrunk))
}

/// Centres for two connectors reaching `reach` from them, as far apart as the face
/// (`polygons`, its room measured by `room_at`) allows, `first` one of them when
/// `keep`; None without room for two.
fn pair(
    room_at: &dyn Fn([f64; 2]) -> f64,
    polygons: &[Vec<[f64; 2]>],
    first: [f64; 2],
    keep: bool,
    reach: f64,
) -> Option<Vec<[f64; 2]>> {
    let need = reach + MARGIN;
    let apart = 2.0 * reach + MARGIN;
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in polygons.iter().flatten() {
        for a in 0..2 {
            lo[a] = lo[a].min(q[a]);
            hi[a] = hi[a].max(q[a]);
        }
    }
    const CELLS: usize = 32;
    let step = (hi[0] - lo[0]).max(hi[1] - lo[1]) / CELLS as f64;
    if step.is_nan() || step <= 0.0 {
        return None;
    }
    let mut spots = Vec::new();
    for i in 0..=CELLS {
        for j in 0..=CELLS {
            let p = [lo[0] + i as f64 * step, lo[1] + j as f64 * step];
            if room_at(p) >= need {
                spots.push(p);
            }
        }
    }
    let far = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let mut best: Option<([f64; 2], [f64; 2], f64)> = None;
    if keep {
        if room_at(first) < need {
            return None;
        }
        for &p in &spots {
            let d = far(first, p);
            if d >= apart && best.is_none_or(|b| d > b.2) {
                best = Some((first, p, d));
            }
        }
    } else {
        for (k, &a) in spots.iter().enumerate() {
            for &b in &spots[k + 1..] {
                let d = far(a, b);
                if d >= apart && best.is_none_or(|x| d > x.2) {
                    best = Some((a, b, d));
                }
            }
        }
    }
    best.map(|(a, b, _)| vec![a, b])
}

/// How deep the piece is under the outline: from points on its face, the nearest
/// surface straight in along `into`.
fn depth(tris: &[Triangle], at: &Plane, centre: [f64; 2], reach: f64, into: D3) -> f64 {
    let mut probes = vec![at.point(centre)];
    for k in 0..8 {
        let a = k as f64 * std::f64::consts::TAU / 8.0;
        probes.push(at.point([centre[0] + reach * a.cos(), centre[1] + reach * a.sin()]));
    }
    let mut best = vec![f64::INFINITY; probes.len()];
    for t in tris {
        let t = t.map(|v| v.map(f64::from));
        for (p, b) in probes.iter().zip(best.iter_mut()) {
            if let Some(h) = crossing(&t, *p, into)
                && h > 1e-6
                && h < *b
            {
                *b = h;
            }
        }
    }
    let least = best.into_iter().fold(f64::INFINITY, f64::min);
    if least.is_finite() { least } else { 0.0 }
}

/// The outline of a connector `half` wide from its centre, on the plane.
fn outline(at: &Plane, centre: [f64; 2], half: f64, square: bool) -> Vec<[f64; 2]> {
    if square {
        return [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
            .map(|[x, y]| [centre[0] + x * half, centre[1] + y * half])
            .to_vec();
    }
    let _ = at;
    let count = ((std::f64::consts::TAU * half / SEGMENT).ceil() as usize).clamp(24, 96);
    (0..count)
        .map(|k| {
            let a = k as f64 * std::f64::consts::TAU / count as f64;
            [centre[0] + half * a.cos(), centre[1] + half * a.sin()]
        })
        .collect()
}

/// A pin standing on the plane along `up`, `height` tall, its tip chamfered.
fn pin(at: &Plane, centre: [f64; 2], half: f64, square: bool, height: f64, up: D3) -> Fitting {
    let flat = outline(at, centre, half, square);
    let base: Vec<Vec3> = flat.iter().map(|&q| at.point(q).map(|c| c as f32)).collect();
    let chamfer = CHAMFER.min(half * 0.25).min(height * 0.3);
    let ring = |shrink: f64, rise: f64| -> Vec<Vec3> {
        flat.iter()
            .map(|q| {
                let s = (half - shrink) / half;
                let p = at.point([
                    centre[0] + (q[0] - centre[0]) * s,
                    centre[1] + (q[1] - centre[1]) * s,
                ]);
                add(p, scale(up, rise)).map(|c| c as f32)
            })
            .collect()
    };
    let rings = vec![base.clone(), ring(0.0, height - chamfer), ring(chamfer, height)];
    let axis = at.point(centre);
    Fitting {
        outline: base,
        tube: tube(&rings, axis, up, true),
    }
}

/// A socket `depth` deep into the piece along `into`.
fn socket(at: &Plane, centre: [f64; 2], half: f64, square: bool, depth: f64, into: D3) -> Fitting {
    let flat = outline(at, centre, half, square);
    let base: Vec<Vec3> = flat.iter().map(|&q| at.point(q).map(|c| c as f32)).collect();
    let bottom: Vec<Vec3> = flat
        .iter()
        .map(|&q| add(at.point(q), scale(into, depth)).map(|c| c as f32))
        .collect();
    let axis = at.point(centre);
    Fitting {
        outline: base.clone(),
        tube: tube(&[base, bottom], axis, into, false),
    }
}

/// Walls between rings stacked along `along` from `axis`, facing away from it (a
/// pin) or towards it (a socket), and the last ring closed facing along (a pin's
/// tip) or back (a socket's bottom, seen from the hole).
fn tube(rings: &[Vec<Vec3>], axis: D3, along: D3, outward: bool) -> Vec<Triangle> {
    let mut tris = Vec::new();
    let radial = |t: &Triangle| -> D3 {
        let c = scale(
            add(add(t[0].map(f64::from), t[1].map(f64::from)), t[2].map(f64::from)),
            1.0 / 3.0,
        );
        let d = sub(c, axis);
        let off = sub(d, scale(along, dot(d, along)));
        if outward { off } else { scale(off, -1.0) }
    };
    for pair in rings.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let n = a.len();
        for i in 0..n {
            let j = (i + 1) % n;
            for t in [[a[i], a[j], b[j]], [a[i], b[j], b[i]]] {
                let want = radial(&t);
                tris.push(facing(t, want));
            }
        }
    }
    if let Some(last) = rings.last() {
        let mut centre = [0f64; 3];
        for v in last {
            for k in 0..3 {
                centre[k] += v[k] as f64 / last.len() as f64;
            }
        }
        let centre = centre.map(|c| c as f32);
        let want = if outward { along } else { scale(along, -1.0) };
        for i in 0..last.len() {
            let t = [centre, last[i], last[(i + 1) % last.len()]];
            tris.push(facing(t, want));
        }
    }
    tris
}

/// A corner of a cap laid on its plane, with its place among the cap's corners.
struct Corner {
    position: Point2<f64>,
    id: usize,
}

impl HasPosition for Corner {
    type Scalar = f64;
    fn position(&self) -> Point2<f64> {
        self.position
    }
}

/// Triangles closing `loops` on the plane (and around `holes`, the outlines of its
/// connectors), facing `want`; None if they cannot be filled cleanly.
fn cap(loops: &[Vec<Vec3>], holes: &[&[Vec3]], at: &Plane, want: D3) -> Option<Vec<Triangle>> {
    let all: Vec<&[Vec3]> = loops
        .iter()
        .map(Vec::as_slice)
        .chain(holes.iter().copied())
        .collect();
    let corners: Vec<Vec3> = all.iter().flat_map(|l| l.iter().copied()).collect();
    let flat: Vec<[f64; 2]> = corners.iter().map(|v| at.flat(v.map(f64::from))).collect();
    let mut cdt: ConstrainedDelaunayTriangulation<Corner> = ConstrainedDelaunayTriangulation::new();
    let mut handles = Vec::with_capacity(corners.len());
    for (id, q) in flat.iter().enumerate() {
        let handle = cdt
            .insert(Corner {
                position: Point2::new(q[0], q[1]),
                id,
            })
            .ok()?;
        // Two corners on one spot: the section folds over itself.
        if cdt.vertex(handle).data().id != id {
            return None;
        }
        handles.push(handle);
    }
    let count = cdt.num_vertices();
    let mut start = 0;
    for l in &all {
        for i in 0..l.len() {
            let (a, b) = (handles[start + i], handles[start + (i + 1) % l.len()]);
            if !cdt.can_add_constraint(a, b) {
                return None;
            }
            cdt.add_constraint(a, b);
        }
        start += l.len();
    }
    if cdt.num_vertices() != count {
        return None;
    }
    let mut polygons = Vec::with_capacity(all.len());
    let mut start = 0;
    for l in &all {
        polygons.push(flat[start..start + l.len()].to_vec());
        start += l.len();
    }
    let mut tris = Vec::new();
    for f in cdt.inner_faces() {
        let [a, b, c] = f.vertices();
        let [pa, pb, pc] = [a.position(), b.position(), c.position()];
        let mid = [(pa.x + pb.x + pc.x) / 3.0, (pa.y + pb.y + pc.y) / 3.0];
        if polygons.iter().filter(|p| contains(p, mid)).count() % 2 == 1 {
            let t = [corners[a.data().id], corners[b.data().id], corners[c.data().id]];
            tris.push(facing(t, want));
        }
    }
    (!tris.is_empty()).then_some(tris)
}

/// Each loop closed on its own with the least-area fill, when a clean cap fails.
fn fan_caps(loops: &[Vec<Vec3>], want: D3) -> Vec<Triangle> {
    let mut tris = Vec::new();
    for l in loops {
        let cycle: Vec<u32> = (0..l.len() as u32).collect();
        for f in crate::split::fill_minimal(&cycle, l) {
            tris.push(facing(f.map(|i| l[i as usize]), want));
        }
    }
    tris
}

/// The triangle turned to face `want`.
fn facing(t: Triangle, want: D3) -> Triangle {
    let p = t.map(|v| v.map(f64::from));
    let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
    if dot(n, want) < 0.0 { [t[0], t[2], t[1]] } else { t }
}

/// The point inside the polygons (even-odd) farthest from their edges, and how far.
fn pole(polygons: &[Vec<[f64; 2]>]) -> Option<([f64; 2], f64)> {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in polygons.iter().flatten() {
        for a in 0..2 {
            lo[a] = lo[a].min(q[a]);
            hi[a] = hi[a].max(q[a]);
        }
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if span.is_nan() || span <= 0.0 {
        return None;
    }
    const CELLS: usize = 24;
    let step = span / CELLS as f64;
    let mut best = ([0.0; 2], f64::NEG_INFINITY);
    for i in 0..=CELLS {
        for j in 0..=CELLS {
            let p = [lo[0] + i as f64 * step, lo[1] + j as f64 * step];
            let r = room(polygons, p);
            if r > best.1 {
                best = (p, r);
            }
        }
    }
    let mut step = step;
    for _ in 0..12 {
        step /= 2.0;
        let around = best.0;
        for i in -2i32..=2 {
            for j in -2i32..=2 {
                let p = [around[0] + i as f64 * step, around[1] + j as f64 * step];
                let r = room(polygons, p);
                if r > best.1 {
                    best = (p, r);
                }
            }
        }
    }
    (best.1 > 0.0).then_some(best)
}

/// Distance from `p` to the nearest edge of the polygons, negative outside them.
fn room(polygons: &[Vec<[f64; 2]>], p: [f64; 2]) -> f64 {
    let mut near = f64::INFINITY;
    let mut inside = false;
    for poly in polygons {
        let n = poly.len();
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l = dx * dx + dy * dy;
            let t = if l > 0.0 {
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (ex, ey) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
            near = near.min((ex * ex + ey * ey).sqrt());
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < dx * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
                inside = !inside;
            }
        }
    }
    if inside { near } else { -near }
}

/// Whether `p` lies inside the polygon (even-odd rule).
fn contains(polygon: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let (a, b) = (polygon[i], polygon[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Volume of the triangles seen from `from`, signed by their facing: on a piece
/// still open at a plane through `from`, the volume it will have once closed.
fn signed_volume(tris: &[Triangle], from: D3) -> f64 {
    tris.iter()
        .map(|t| {
            let [a, b, c] = t.map(|v| sub(v.map(f64::from), from));
            dot(a, cross(b, c)) / 6.0
        })
        .sum()
}

/// Largest side of the box around the triangles.
fn extent(tris: &[Triangle]) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for v in tris.iter().flatten() {
        for a in 0..3 {
            lo[a] = lo[a].min(v[a] as f64);
            hi[a] = hi[a].max(v[a] as f64);
        }
    }
    (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max).max(1e-6)
}

struct UnionFind(Vec<usize>);

impl UnionFind {
    fn new(n: usize) -> UnionFind {
        UnionFind((0..n).collect())
    }

    fn find(&mut self, mut a: usize) -> usize {
        while self.0[a] != a {
            self.0[a] = self.0[self.0[a]];
            a = self.0[a];
        }
        a
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

fn add(a: D3, b: D3) -> D3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: D3, b: D3) -> D3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: D3, s: f64) -> D3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: D3, b: D3) -> D3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(a: D3) -> f64 {
    dot(a, a).sqrt()
}

fn normalize(a: D3) -> D3 {
    scale(a, 1.0 / length(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    /// A closed box from `lo` to `hi`, each face split in `n` by `n` squares; facing
    /// in for a cavity's wall.
    fn cuboid(tris: &mut Vec<Triangle>, lo: [f32; 3], hi: [f32; 3], n: usize, inward: bool) {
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
                        for t in [[0, 1, 2], [0, 2, 3]] {
                            let mut tri = t.map(|k| quad[k]);
                            if side == inward {
                                tri.swap(1, 2);
                            }
                            tris.push(tri);
                        }
                    }
                }
            }
        }
    }

    fn closed(tris: &[Triangle]) -> bool {
        let mut mesh = Mesh::default();
        for t in tris {
            mesh.push(t);
        }
        let report = crate::repair::check(&mesh);
        report.holes == 0 && report.non_manifold.is_empty() && report.open.is_empty()
    }

    fn across(z: f32, connector: Shape) -> Cut {
        Cut {
            origin: [5.0, 5.0, z],
            normal: [0.0, 0.0, 1.0],
            radius: 100.0,
            connector: Connector {
                shape: connector,
                diameter: 4.0,
                length: 3.0,
                side: PinSide::Front,
                pair: false,
                at: None,
            },
        }
    }

    #[test]
    fn a_plane_cuts_a_box_in_two_closed_pieces() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [10.0, 10.0, 10.0], 3, false);
        let cut = cut(tris, &[across(4.3, Shape::None)], Fit::default());
        assert_eq!(cut.pieces.len(), 2);
        assert_eq!(cut.cuts[0].faces, 1);
        let mut volumes: Vec<f64> = cut.pieces.iter().map(|p| volume(p)).collect();
        volumes.sort_by(f64::total_cmp);
        assert!((volumes[0] - 430.0).abs() < 0.1, "{volumes:?}");
        assert!((volumes[1] - 570.0).abs() < 0.1, "{volumes:?}");
        assert!(cut.pieces.iter().all(|p| closed(p)));
    }

    #[test]
    fn a_pin_and_its_socket_close_both_pieces() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [10.0, 10.0, 10.0], 3, false);
        let fit = Fit {
            clearance: 0.2,
            gap: 0.0,
        };
        let cut = cut(tris, &[across(5.0, Shape::Round)], fit);
        assert_eq!(cut.cuts[0].connectors, 1, "{:?}", cut.cuts[0]);
        assert_eq!(cut.cuts[0].shrunk, 0);
        assert_eq!(cut.pieces.len(), 2);
        assert!(cut.pieces.iter().all(|p| closed(p)));
        // The pin (on the front, upper piece) adds what the wider socket takes away, and a little less.
        let total: f64 = cut.pieces.iter().map(|p| volume(p)).sum();
        let pin = std::f64::consts::PI * 4.0 * 3.0;
        let hole = std::f64::consts::PI * 2.2 * 2.2 * 3.2;
        assert!((total - (1000.0 + pin - hole)).abs() < 1.5, "{total}");
    }

    #[test]
    fn a_magnet_gets_a_hole_on_both_faces() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [10.0, 10.0, 10.0], 2, false);
        let cut = cut(tris, &[across(5.0, Shape::Magnet)], Fit::default());
        assert_eq!(cut.cuts[0].connectors, 1);
        assert!(cut.pieces.iter().all(|p| closed(p)));
        let total: f64 = cut.pieces.iter().map(|p| volume(p)).sum();
        let holes = 2.0 * std::f64::consts::PI * 4.0 * 3.0;
        assert!((total - (1000.0 - holes)).abs() < 1.5, "{total}");
    }

    #[test]
    fn only_the_loops_inside_the_disc_are_cut() {
        // Two posts on a base: a disc around one post cuts that post alone.
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0, 0.0, 0.0], [30.0, 10.0, 2.0], 2, false);
        cuboid(&mut tris, [2.0, 2.0, 2.0], [8.0, 8.0, 20.0], 2, false);
        cuboid(&mut tris, [22.0, 2.0, 2.0], [28.0, 8.0, 20.0], 2, false);
        let mut c = across(10.0, Shape::None);
        c.radius = 8.0;
        let cut = cut(tris, &[c], Fit::default());
        assert_eq!(cut.cuts[0].faces, 1);
        assert_eq!(cut.pieces.len(), 2);
        let mut volumes: Vec<f64> = cut.pieces.iter().map(|p| volume(p)).collect();
        volumes.sort_by(f64::total_cmp);
        assert!((volumes[0] - 360.0).abs() < 0.5, "{volumes:?}");
    }

    #[test]
    fn a_hollow_box_is_cut_along_a_ring() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [20.0, 20.0, 20.0], 2, false);
        cuboid(&mut tris, [3.0, 3.0, 3.0], [17.0, 17.0, 17.0], 2, true);
        // A pin cannot fit in a 3 mm wall with its margin and clearance: left out.
        let cut = cut(
            tris,
            &[Cut {
                origin: [10.0, 10.0, 10.0],
                ..across(10.0, Shape::Round)
            }],
            Fit {
                clearance: 0.2,
                gap: 0.0,
            },
        );
        assert_eq!(cut.pieces.len(), 2);
        assert_eq!(cut.cuts[0].skipped + cut.cuts[0].connectors, 1);
        assert!(cut.pieces.iter().all(|p| closed(p)));
        let total: f64 = cut.pieces.iter().map(|p| volume(p)).sum();
        assert!(total < 8000.0 - 2744.0 + 300.0, "{total}");
    }

    /// A ring lying flat around the Z axis, its tube `r` thick around a circle `big` wide.
    fn torus(big: f32, r: f32) -> Vec<Triangle> {
        let (nu, nv) = (36, 12);
        // Wrapped, so the seams close.
        let at = |i: usize, j: usize| {
            let (u, v) = (
                (i % nu) as f32 * std::f32::consts::TAU / nu as f32,
                (j % nv) as f32 * std::f32::consts::TAU / nv as f32,
            );
            [
                (big + r * v.cos()) * u.cos(),
                (big + r * v.cos()) * u.sin(),
                r * v.sin(),
            ]
        };
        let mut tris = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                tris.push([a, b, c]);
                tris.push([a, c, d]);
            }
        }
        tris
    }

    #[test]
    fn a_ring_cut_once_stays_whole() {
        let ring = Cut {
            origin: [10.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            radius: 5.0,
            connector: across(0.0, Shape::None).connector,
        };
        let once = cut(torus(10.0, 3.0), &[ring], Fit::default());
        assert_eq!(once.pieces.len(), 1);
        assert_eq!(once.cuts[0].faces, 0);
        // Across both sides of the ring, it falls in two halves.
        let twice = cut(torus(10.0, 3.0), &[Cut { radius: 30.0, ..ring }], Fit::default());
        assert_eq!(twice.pieces.len(), 2);
        assert_eq!(twice.cuts[0].faces, 2);
        assert!(twice.pieces.iter().all(|p| closed(p)));
    }

    #[test]
    fn a_gap_takes_material_off_both_faces() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [10.0, 10.0, 10.0], 2, false);
        let cut = cut(
            tris,
            &[across(5.0, Shape::None)],
            Fit {
                clearance: 0.0,
                gap: 1.0,
            },
        );
        assert_eq!(cut.pieces.len(), 2);
        assert!(cut.pieces.iter().all(|p| closed(p)));
        let total: f64 = cut.pieces.iter().map(|p| volume(p)).sum();
        assert!((total - 900.0).abs() < 0.1, "{total}");
    }

    #[test]
    fn a_pin_spans_the_gap() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [10.0, 10.0, 10.0], 2, false);
        let fit = Fit {
            clearance: 0.2,
            gap: 1.0,
        };
        let cut = cut(tris, &[across(5.0, Shape::Square)], fit);
        assert_eq!(cut.cuts[0].connectors, 1, "{:?}", cut.cuts[0]);
        assert!(cut.pieces.iter().all(|p| closed(p)));
        // The pin stands 1 mm over the gap and 3 mm into its socket, less its chamfer.
        let total: f64 = cut.pieces.iter().map(|p| volume(p)).sum();
        let pin = 16.0 * 4.0 - 16.0 * 0.4 * 0.4 / 2.0;
        let hole = 4.4 * 4.4 * 3.2;
        assert!((total - (900.0 + pin - hole)).abs() < 0.3, "{total}");
    }

    #[test]
    fn a_pair_of_pins_goes_far_apart() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [30.0, 10.0, 10.0], 3, false);
        let mut c = across(5.0, Shape::Round);
        c.connector.pair = true;
        let fit = Fit {
            clearance: 0.2,
            gap: 0.0,
        };
        let cut = cut(tris, &[c], fit);
        assert_eq!(cut.cuts[0].connectors, 2, "{:?}", cut.cuts[0]);
        assert_eq!(cut.cuts[0].shrunk, 0);
        assert!(cut.pieces.iter().all(|p| closed(p)));
        let total: f64 = cut.pieces.iter().map(|p| volume(p)).sum();
        let pin = std::f64::consts::PI * 4.0 * 3.0;
        let hole = std::f64::consts::PI * 2.2 * 2.2 * 3.2;
        assert!((total - (3000.0 + 2.0 * (pin - hole))).abs() < 3.0, "{total}");
        // The pins (and their sockets) go to both ends of the face.
        let tips: Vec<f32> = cut
            .pieces
            .iter()
            .flatten()
            .flatten()
            .filter(|v| v[2] > 1.5 && v[2] < 3.0)
            .map(|v| v[0])
            .collect();
        assert!(
            tips.iter().any(|&x| x < 8.0) && tips.iter().any(|&x| x > 22.0),
            "{tips:?}"
        );
    }

    #[test]
    fn a_pin_goes_where_it_is_asked() {
        let mut tris = Vec::new();
        cuboid(&mut tris, [0.0; 3], [30.0, 10.0, 10.0], 3, false);
        let mut c = across(5.0, Shape::Round);
        c.connector.at = Some([24.0, 5.0, 7.0]);
        let cut = cut(tris, &[c], Fit::default());
        assert_eq!(cut.cuts[0].connectors, 1, "{:?}", cut.cuts[0]);
        assert!(cut.pieces.iter().all(|p| closed(p)));
        // The pin and its socket reach down from the face at x = 24.
        let tips: Vec<f32> = cut
            .pieces
            .iter()
            .flatten()
            .flatten()
            .filter(|v| v[2] > 1.5 && v[2] < 3.0)
            .map(|v| v[0])
            .collect();
        assert!(!tips.is_empty());
        assert!(tips.iter().all(|&x| (x - 24.0).abs() < 2.5), "{tips:?}");
    }
}
