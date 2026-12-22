//! The model with the viewer's changes made for real, to save (the Save action):
//! repaired, hollowed (filled cavities left solid), drain holes cut through to the
//! cavities, scaled and turned, then rested on the bed as the viewer shows it. And
//! the writers for the formats it can be saved as: binary STL, OBJ and 3MF.
//!
//! The walls of the cavities are written last, one cavity after another, and their
//! runs go in the notes saved beside the model (`sidecar`), so the app knows them
//! when the model is opened again. Cavities it already had (from those notes) are
//! kept unless filled or hollowed anew, and repairing leaves them alone.
//!
//! A hole is cut by removing the triangles whose centre lies inside its cylinder,
//! which leaves one ragged loop on the outside and one on the cavity wall, and
//! joining the two loops with a strip of triangles, matched by their angle around
//! the hole's axis. The model stays closed. A hole that does not leave exactly those
//! two loops (it reaches no cavity, or meets another hole) is left uncut.

use std::collections::{HashMap, HashSet};

use crate::mesh::{Mesh, Triangle, TriangleSource, Vec3};
use crate::segment::Surface;

/// What to change, as the viewer shows it.
#[derive(Debug, Clone, Default)]
pub struct Edits {
    /// Cavities the model already has, from its notes, and whether each was filled.
    pub cavities: Vec<(crate::sidecar::CavityNote, bool)>,
    /// Start from the model as the Repair action repairs it.
    pub repaired: bool,
    /// Hollowed anew; the cavities it already had go.
    pub hollow: Option<Hollowing>,
    /// Drain holes, in the file's coordinates.
    pub holes: Vec<Hole>,
    /// Per axis, 1 being the file's size.
    pub scale: Vec3,
    /// Degrees about X, Y and Z, applied in that order (three.js' `XYZ` Euler).
    pub rotation: Vec3,
}

#[derive(Debug, Clone)]
pub struct Hollowing {
    /// Wall thickness in mm, on the scaled model.
    pub wall: f32,
    /// Cavities filled back to solid, by index (largest first, as `hollow` lists them).
    pub filled: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
pub struct Hole {
    /// Where it starts on the surface, and its direction in (unit).
    pub at: Vec3,
    pub dir: Vec3,
    /// How far in it goes, past the cavity wall.
    pub length: f32,
    pub diameter: f32,
}

/// The saved model, its notes (without the hash, which the written bytes give) and
/// how many holes could not be cut.
pub struct Saved {
    pub mesh: Mesh,
    pub notes: crate::sidecar::Notes,
    pub failed: usize,
}

/// How far a hole reaches back outside the surface, to take the triangles around
/// its mouth on a curved surface (mm, as the viewer's lip).
const LIP: f32 = 0.3;

/// Not a cavity's wall, in the tags kept beside the triangles; cavity `k` is `k + 1`.
const SOLID: u32 = 0;

/// The model with the changes made, before it is scaled and turned: its triangles,
/// the tag of each (`SOLID` or a cavity), the volume of each cavity and how many
/// holes could not be cut.
struct Prepared {
    tris: Vec<Triangle>,
    tags: Vec<u32>,
    volumes: Vec<f64>,
    failed: usize,
}

pub fn apply(src: &dyn TriangleSource, edits: &Edits) -> Saved {
    let Prepared {
        mut tris,
        tags,
        volumes,
        failed,
    } = prepare(src, edits);
    place(&mut tris, edits.scale, edits.rotation);
    // The model's own surface first, then each cavity's wall in a run.
    let mut order: Vec<usize> = (0..tris.len()).collect();
    order.sort_by_key(|&t| tags[t]);
    let mut mesh = Mesh::default();
    let mut notes = crate::sidecar::Notes {
        wall: edits.hollow.as_ref().map(|h| h.wall),
        cavities: Vec::new(),
        holes: edits.holes.len() - failed,
    };
    let mut run_tag = SOLID;
    for (i, &t) in order.iter().enumerate() {
        mesh.push(&tris[t]);
        let tag = tags[t];
        if tag == SOLID {
            continue;
        }
        if tag != run_tag {
            run_tag = tag;
            notes.cavities.push(crate::sidecar::CavityNote {
                volume: volumes[tag as usize - 1],
                start: i as u32,
                count: 0,
            });
        }
        if let Some(run) = notes.cavities.last_mut() {
            run.count += 1;
        }
    }
    Saved { mesh, notes, failed }
}

fn prepare(src: &dyn TriangleSource, edits: &Edits) -> Prepared {
    let mut all: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| all.push(*t));
    // The model's own surface, and the walls of the cavities it had.
    let mut owner = vec![usize::MAX; all.len()];
    for (k, (cavity, _)) in edits.cavities.iter().enumerate() {
        let end = (cavity.start + cavity.count).min(all.len() as u32);
        for t in cavity.start..end {
            owner[t as usize] = k;
        }
    }
    let mut outer = Mesh::default();
    for (t, tri) in all.iter().enumerate() {
        if owner[t] == usize::MAX {
            outer.push(tri);
        }
    }
    if edits.repaired {
        outer = crate::repair::fix(&outer).0;
    }
    let mut tris = triangles(&outer);
    let mut tags = vec![SOLID; tris.len()];
    let mut volumes: Vec<f64> = Vec::new();
    let mut walls_of = |walls: &[Triangle], volume: f64, tris: &mut Vec<Triangle>, tags: &mut Vec<u32>| {
        volumes.push(volume);
        let tag = volumes.len() as u32;
        tris.extend_from_slice(walls);
        tags.resize(tris.len(), tag);
    };
    let scaled = edits.scale.iter().map(|&s| s.abs() as f64).product::<f64>();
    if let Some(hollowing) = &edits.hollow {
        let hollowed = crate::hollow::hollow(&outer, hollowing.wall, edits.scale);
        let inner = triangles(&hollowed.inner);
        let mut start = 0;
        for (i, cavity) in hollowed.cavities.iter().enumerate() {
            if !hollowing.filled.contains(&i) {
                let walls = tidy(&inner[start..start + cavity.triangles]);
                // Where tidying took out a sliver, the wall closes again.
                let mut closed = crate::repair::patches(&walls);
                closed.extend(walls);
                walls_of(&closed, cavity.volume, &mut tris, &mut tags);
            }
            start += cavity.triangles;
        }
    } else {
        for (k, (cavity, filled)) in edits.cavities.iter().enumerate() {
            if !filled {
                let walls: Vec<Triangle> = (0..all.len())
                    .filter(|&t| owner[t] == k)
                    .map(|t| all[t])
                    .collect();
                walls_of(&walls, cavity.volume * scaled, &mut tris, &mut tags);
            }
        }
    }
    let failed = if edits.holes.is_empty() {
        0
    } else {
        cut_holes(&mut tris, &mut tags, &edits.holes)
    };
    Prepared {
        tris,
        tags,
        volumes,
        failed,
    }
}

/// Pieces of the model cut apart, scaled (mm) but not turned, and what each cut did.
pub struct Parts {
    pub pieces: Vec<Vec<Triangle>>,
    pub cuts: Vec<crate::cut::Outcome>,
    /// Holes that could not be cut.
    pub failed: usize,
}

/// The model with the changes made, scaled and cut by `cuts` (in the file's
/// coordinates; their sizes in mm).
pub fn parts(
    src: &dyn TriangleSource,
    edits: &Edits,
    cuts: &[crate::cut::Cut],
    fit: crate::cut::Fit,
) -> Parts {
    let Prepared { mut tris, failed, .. } = prepare(src, edits);
    let s = edits.scale;
    let mirrored = s.iter().filter(|&&s| s < 0.0).count() % 2 == 1;
    for t in &mut tris {
        *t = t.map(|v| [0, 1, 2].map(|a| v[a] * s[a]));
        if mirrored {
            t.swap(1, 2);
        }
    }
    // A plane's normal scales by the inverse.
    let scaled: Vec<crate::cut::Cut> = cuts
        .iter()
        .map(|c| crate::cut::Cut {
            origin: [0, 1, 2].map(|a| c.origin[a] * s[a]),
            normal: [0, 1, 2].map(|a| c.normal[a] / s[a]),
            connector: crate::cut::Connector {
                at: c.connector.at.map(|p| [0, 1, 2].map(|a| p[a] * s[a])),
                ..c.connector
            },
            ..*c
        })
        .collect();
    let cut = crate::cut::cut(tris, &scaled, fit);
    Parts {
        pieces: cut.pieces,
        cuts: cut.cuts,
        failed,
    }
}

/// Space left between pieces laid out side by side, mm.
const SPACING: f32 = 5.0;

/// Each piece turned by `rotation` and rested on the bed; laid out in a row along X
/// when `row`, each centred over the origin otherwise.
pub fn lay_out(pieces: &mut [Vec<Triangle>], rotation: Vec3, row: bool) {
    for piece in pieces.iter_mut() {
        place(piece, [1.0; 3], rotation);
    }
    if !row {
        return;
    }
    let widths: Vec<(f32, f32)> = pieces
        .iter()
        .map(|p| {
            p.iter()
                .flatten()
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v[0]), hi.max(v[0])))
        })
        .collect();
    let total: f32 =
        widths.iter().map(|(lo, hi)| hi - lo).sum::<f32>() + SPACING * (pieces.len().max(1) - 1) as f32;
    let mut x = -total / 2.0;
    for (piece, (lo, hi)) in pieces.iter_mut().zip(widths) {
        let shift = x - lo;
        for v in piece.iter_mut().flatten() {
            v[0] += shift;
        }
        x += hi - lo + SPACING;
    }
}

/// Corners closer than this (mm) are one: the cavity walls are traced through a
/// grid and come with slivers where the wall passes right by a grid point.
const SNAP: f32 = 1e-3;

/// The triangles with corners closer than `SNAP` merged and those left without area
/// or doubled dropped; a triangle doubled the other way round folds back on itself,
/// so both go.
fn tidy(tris: &[Triangle]) -> Vec<Triangle> {
    let cell = |v: Vec3| v.map(|c| (c / SNAP).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut points: Vec<Vec3> = Vec::new();
    let mut snap = |v: Vec3| -> u32 {
        let [x, y, z] = cell(v);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &p in grid.get(&[x + dx, y + dy, z + dz]).into_iter().flatten() {
                        let q = points[p as usize];
                        if (0..3).all(|a| (q[a] - v[a]).abs() <= SNAP) {
                            return p;
                        }
                    }
                }
            }
        }
        points.push(v);
        let id = points.len() as u32 - 1;
        grid.entry([x, y, z]).or_default().push(id);
        id
    };
    let faces: Vec<[u32; 3]> = tris
        .iter()
        .map(|t| t.map(&mut snap))
        .filter(|f| f[0] != f[1] && f[1] != f[2] && f[0] != f[2])
        .collect();
    // Each face by its corners in order from the lowest, so a turned copy differs.
    let key = |f: &[u32; 3]| {
        let i = (0..3).min_by_key(|&i| f[i]).unwrap_or(0);
        [f[i], f[(i + 1) % 3], f[(i + 2) % 3]]
    };
    let mut seen: HashMap<[u32; 3], usize> = HashMap::new();
    for f in &faces {
        *seen.entry(key(f)).or_default() += 1;
    }
    let mut kept: HashSet<[u32; 3]> = HashSet::new();
    faces
        .iter()
        .filter(|f| {
            let k = key(f);
            let turned = [k[0], k[2], k[1]];
            !seen.contains_key(&turned) && kept.insert(k)
        })
        .map(|f| f.map(|v| points[v as usize]))
        .collect()
}

fn triangles(mesh: &Mesh) -> Vec<Triangle> {
    let mut tris = Vec::with_capacity(mesh.positions.len() / 9);
    mesh.for_each_triangle(&mut |t| tris.push(*t));
    tris
}

/// Scales, turns, then centres the model over the origin resting on z = 0.
fn place(tris: &mut [Triangle], scale: Vec3, rotation: Vec3) {
    let [x, y, z] = rotation.map(|d| (d as f64).to_radians());
    let (sx, cx, sy, cy, sz, cz) = (x.sin(), x.cos(), y.sin(), y.cos(), z.sin(), z.cos());
    // Rx · Ry · Rz, rows.
    let m = [
        [cy * cz, -cy * sz, sy],
        [cx * sz + sx * sy * cz, cx * cz - sx * sy * sz, -sx * cy],
        [sx * sz - cx * sy * cz, sx * cz + cx * sy * sz, cx * cy],
    ];
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut turned: Vec<[[f64; 3]; 3]> = Vec::with_capacity(tris.len());
    for t in tris.iter() {
        turned.push(t.map(|v| {
            let s = [0, 1, 2].map(|a| v[a] as f64 * scale[a] as f64);
            let p = m.map(|row| row[0] * s[0] + row[1] * s[1] + row[2] * s[2]);
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
            p
        }));
    }
    let shift = [-(lo[0] + hi[0]) / 2.0, -(lo[1] + hi[1]) / 2.0, -lo[2]];
    // Mirrored by a negative scale, triangles would face inwards.
    let mirrored = scale.iter().filter(|&&s| s < 0.0).count() % 2 == 1;
    for (t, p) in tris.iter_mut().zip(turned) {
        *t = p.map(|v| [0, 1, 2].map(|a| (v[a] + shift[a]) as f32));
        if mirrored {
            t.swap(1, 2);
        }
    }
}

/// Cuts each hole through the model and its cavity wall, keeping `tags` beside the
/// triangles (the lining is the model's own); returns how many could not be cut.
fn cut_holes(tris: &mut Vec<Triangle>, tags: &mut Vec<u32>, holes: &[Hole]) -> usize {
    let surface = Surface::weld(tris);
    let mut removed = vec![false; tris.len()];
    let mut strips: Vec<[u32; 3]> = Vec::new();
    let mut failed = 0;
    for hole in holes {
        let inside: Vec<usize> = (0..tris.len())
            .filter(|&t| !removed[t] && within(hole, &tris[t]))
            .collect();
        match strip(hole, &inside, &removed, &surface) {
            Some(faces) => {
                for &t in &inside {
                    removed[t] = true;
                }
                strips.extend(faces);
            }
            None => failed += 1,
        }
    }
    let mut kept = Vec::with_capacity(tris.len());
    let mut kept_tags = Vec::with_capacity(tris.len());
    for ((t, tag), r) in tris.iter().zip(tags.iter()).zip(&removed) {
        if !r {
            kept.push(*t);
            kept_tags.push(*tag);
        }
    }
    kept.extend(strips.iter().map(|f| f.map(|v| surface.points[v as usize])));
    kept_tags.resize(kept.len(), SOLID);
    *tris = kept;
    *tags = kept_tags;
    failed
}

/// Whether the triangle's centre lies inside the hole's cylinder.
fn within(hole: &Hole, t: &Triangle) -> bool {
    let c = [0, 1, 2].map(|a| (t[0][a] + t[1][a] + t[2][a]) / 3.0 - hole.at[a]);
    let along = c[0] * hole.dir[0] + c[1] * hole.dir[1] + c[2] * hole.dir[2];
    if along <= -LIP || along >= hole.length {
        return false;
    }
    let across = [0, 1, 2].map(|a| c[a] - along * hole.dir[a]);
    let r = hole.diameter / 2.0;
    across[0] * across[0] + across[1] * across[1] + across[2] * across[2] < r * r
}

/// The strip lining a hole once the triangles `inside` are taken out: the two loops
/// they leave (outside and on the cavity wall) joined by angle around the axis. None
/// when they do not leave exactly two loops turning opposite ways.
fn strip(hole: &Hole, inside: &[usize], removed: &[bool], surface: &Surface) -> Option<Vec<[u32; 3]>> {
    if inside.is_empty() {
        return None;
    }
    let gone: HashSet<usize> = inside.iter().copied().collect();
    // Edges of the triangles taken out, by their welded corners.
    let mut cut: HashSet<(u32, u32)> = HashSet::new();
    for &t in inside {
        let c = surface.corners[t];
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            cut.insert((a.min(b), a.max(b)));
        }
    }
    // The loops: edges of the triangles left that a removed one shared, turned
    // around (the strip runs each the other way).
    let mut next: HashMap<u32, u32> = HashMap::new();
    for (t, c) in surface.corners.iter().enumerate() {
        if removed[t] || gone.contains(&t) {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            if a != b && cut.contains(&(a.min(b), a.max(b))) && next.insert(b, a).is_some() {
                // A corner the loop passes twice: not a simple ring.
                return None;
            }
        }
    }
    let mut loops: Vec<Vec<u32>> = Vec::new();
    let mut left = next.clone();
    while let Some(&start) = left.keys().min() {
        let mut ring = vec![start];
        let mut at = start;
        loop {
            let to = left.remove(&at)?;
            if to == start {
                break;
            }
            ring.push(to);
            at = to;
        }
        loops.push(ring);
    }
    if loops.len() != 2 {
        return None;
    }
    let along = |v: u32| {
        let p = surface.points[v as usize];
        (0..3)
            .map(|a| (p[a] - hole.at[a]) as f64 * hole.dir[a] as f64)
            .sum::<f64>()
    };
    let depth = |ring: &[u32]| ring.iter().map(|&v| along(v)).sum::<f64>() / ring.len() as f64;
    loops.sort_by(|a, b| depth(a).total_cmp(&depth(b)));
    let (outer, mut inner) = (loops[0].clone(), loops[1].clone());
    // The cavity wall's loop, walked the other way, so both turn alike.
    inner.reverse();

    // Angles around the axis.
    let d = hole.dir.map(f64::from);
    let helper = if d[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let e1 = normalize(cross(d, helper));
    let e2 = cross(d, e1);
    let angle = |v: u32| {
        let p = surface.points[v as usize];
        let q = [0, 1, 2].map(|a| (p[a] - hole.at[a]) as f64);
        dot(q, e2).atan2(dot(q, e1))
    };
    let wrap = |a: f64| (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    // How far round each corner is from the first corner of the outer loop.
    let progress = |ring: &[u32], from: f64| {
        let mut out = Vec::with_capacity(ring.len() + 1);
        let mut total = wrap(angle(ring[0]) - from);
        out.push(total);
        for i in 0..ring.len() {
            total += wrap(angle(ring[(i + 1) % ring.len()]) - angle(ring[i]));
            out.push(total);
        }
        out
    };
    let start = angle(outer[0]);
    // The inner loop from the corner nearest the outer loop's start.
    let first = (0..inner.len()).min_by(|&a, &b| {
        wrap(angle(inner[a]) - start)
            .abs()
            .total_cmp(&wrap(angle(inner[b]) - start).abs())
    })?;
    inner.rotate_left(first);
    let po = progress(&outer, start);
    let pi = progress(&inner, start);
    let turn = |p: &[f64]| p[p.len() - 1] - p[0];
    // Each must go once round, the same way.
    let (to, ti) = (turn(&po), turn(&pi));
    if (to.abs() - std::f64::consts::TAU).abs() > 1.0
        || to.signum() != ti.signum()
        || (ti.abs() - to.abs()).abs() > 1.0
    {
        return None;
    }
    let sign = to.signum();
    let (no, ni) = (outer.len(), inner.len());
    let mut faces = Vec::with_capacity(no + ni);
    let (mut a, mut b) = (0, 0);
    while a < no || b < ni {
        let take_outer = b == ni || (a < no && po[a + 1] * sign <= pi[b + 1] * sign);
        if take_outer {
            faces.push([outer[a], outer[(a + 1) % no], inner[b % ni]]);
            a += 1;
        } else {
            faces.push([inner[(b + 1) % ni], inner[b], outer[a % no]]);
            b += 1;
        }
    }
    Some(faces)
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

/// Binary STL.
pub fn write_stl(mesh: &Mesh) -> Vec<u8> {
    let count = mesh.positions.len() / 9;
    let mut out = Vec::with_capacity(84 + count * 50);
    let mut header = [0u8; 80];
    let note = b"Open Mesh Organizer";
    header[..note.len()].copy_from_slice(note);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(count as u32).to_le_bytes());
    mesh.for_each_triangle(&mut |t| {
        let e1 = [0, 1, 2].map(|a| t[1][a] - t[0][a]);
        let e2 = [0, 1, 2].map(|a| t[2][a] - t[0][a]);
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let n = if l > 0.0 { n.map(|c| c / l) } else { [0.0; 3] };
        for c in n.iter().chain(t.iter().flatten()) {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    });
    out
}

/// The corners welded into a vertex list, for the indexed formats.
fn indexed(mesh: &Mesh) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut ids: HashMap<[u32; 3], u32> = HashMap::new();
    let mut vertices = Vec::new();
    let mut faces = Vec::with_capacity(mesh.positions.len() / 9);
    mesh.for_each_triangle(&mut |t| {
        faces.push(t.map(|v| {
            *ids.entry(v.map(f32::to_bits)).or_insert_with(|| {
                vertices.push(v);
                vertices.len() as u32 - 1
            })
        }));
    });
    (vertices, faces)
}

/// Wavefront OBJ, Z up as the model is shown (the reader turns Y-up files on load).
pub fn write_obj(mesh: &Mesh) -> Vec<u8> {
    use std::fmt::Write;
    let (vertices, faces) = indexed(mesh);
    let mut out = String::from("# Open Mesh Organizer\n");
    for v in &vertices {
        // Stored Y up, as OBJ files are.
        let _ = writeln!(out, "v {} {} {}", v[0], v[2], -v[1]);
    }
    for f in &faces {
        let _ = writeln!(out, "f {} {} {}", f[0] + 1, f[1] + 1, f[2] + 1);
    }
    out.into_bytes()
}

/// 3MF: one object in millimetres, in a zip with its entries stored uncompressed.
pub fn write_3mf(mesh: &Mesh) -> Vec<u8> {
    write_3mf_objects(&[mesh], None)
}

/// 3MF with each mesh an object of its own, named `{name} {n}` when `name` is given.
pub fn write_3mf_objects(meshes: &[&Mesh], name: Option<&str>) -> Vec<u8> {
    use std::fmt::Write;
    let mut model = String::with_capacity(meshes.iter().map(|m| m.positions.len() * 12).sum());
    model.push_str(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<model unit=\"millimeter\" xml:lang=\"en-US\" ",
        "xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n",
        "<resources>\n"
    ));
    for (i, mesh) in meshes.iter().enumerate() {
        let (vertices, faces) = indexed(mesh);
        let id = i + 1;
        match name {
            Some(name) => {
                let name = name
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('"', "&quot;");
                let _ = writeln!(
                    model,
                    "<object id=\"{id}\" type=\"model\" name=\"{name} {id}\"><mesh><vertices>"
                );
            }
            None => {
                let _ = writeln!(model, "<object id=\"{id}\" type=\"model\"><mesh><vertices>");
            }
        }
        for v in &vertices {
            let _ = writeln!(model, "<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", v[0], v[1], v[2]);
        }
        model.push_str("</vertices><triangles>\n");
        for f in &faces {
            let _ = writeln!(
                model,
                "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                f[0], f[1], f[2]
            );
        }
        model.push_str("</triangles></mesh></object>\n");
    }
    model.push_str("</resources>\n<build>");
    for i in 0..meshes.len() {
        let _ = write!(model, "<item objectid=\"{}\"/>", i + 1);
    }
    model.push_str("</build>\n</model>\n");
    let types = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
        "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
        "<Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>",
        "</Types>\n"
    );
    let rels = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
        "<Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" ",
        "Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>",
        "</Relationships>\n"
    );
    stored_zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("3D/3dmodel.model", model.as_bytes()),
    ])
}

/// A zip archive of `entries`, stored without compression.
fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        // Local header: version 2.0, no flags, stored, no date.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        // Extra, comment, disk, internal and external attributes.
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let table: [u32; 256] = std::array::from_fn(|i| {
        (0..8).fold(i as u32, |c, _| {
            if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            }
        })
    });
    !data
        .iter()
        .fold(!0u32, |c, &b| table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed box from `lo` to `hi`, facing out, or in when `inward`.
    fn cube(mesh: &mut Mesh, lo: f32, hi: f32, inward: bool) {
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
            // Fine enough for a round hole to take a ring of triangles.
            let n = 40;
            for i in 0..n {
                for j in 0..n {
                    let at = |u: usize, v: usize| {
                        let (u, v) = (u as f32 / n as f32, v as f32 / n as f32);
                        [0, 1, 2].map(|k| {
                            a[k] + (b[k] - a[k]) * u + (d[k] - a[k]) * v + (a[k] - b[k] + c[k] - d[k]) * u * v
                        })
                    };
                    let (q0, q1, q2, q3) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                    if inward {
                        mesh.push(&[q0, q2, q1]);
                        mesh.push(&[q0, q3, q2]);
                    } else {
                        mesh.push(&[q0, q1, q2]);
                        mesh.push(&[q0, q2, q3]);
                    }
                }
            }
        }
    }

    #[test]
    fn a_hole_through_to_a_cavity_keeps_the_model_closed() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 20.0, false);
        cube(&mut mesh, 2.0, 18.0, true);
        let mut tris = triangles(&mesh);
        let before = tris.len();
        let hole = Hole {
            at: [10.0, 10.0, 20.0],
            dir: [0.0, 0.0, -1.0],
            length: 2.5,
            diameter: 4.0,
        };
        let mut tags = vec![SOLID; tris.len()];
        assert_eq!(cut_holes(&mut tris, &mut tags, &[hole]), 0);
        assert_eq!(tags.len(), tris.len());
        assert_ne!(tris.len(), before);
        let mut cut = Mesh::default();
        for t in &tris {
            cut.push(t);
        }
        let report = crate::repair::check(&cut);
        assert_eq!((report.holes, report.flipped), (0, 0));
        assert!(report.non_manifold.is_empty());
        // Outside and cavity are one shell now, the cavity's volume taken out.
        assert_eq!(report.shells.len(), 1);
        let volume = report.shells[0].volume;
        // The wall the hole goes through, about π·2²·2 mm³, is gone too.
        assert!(
            volume < 8000.0 - 4096.0 - 15.0 && volume > 8000.0 - 4096.0 - 40.0,
            "{volume}"
        );
    }

    #[test]
    fn cavities_saved_come_back_from_the_notes_and_can_be_filled() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 20.0, false);
        let edits = Edits {
            hollow: Some(Hollowing {
                wall: 2.0,
                filled: vec![],
            }),
            scale: [1.0; 3],
            ..Default::default()
        };
        let saved = apply(&mesh, &edits);
        assert_eq!(saved.notes.wall, Some(2.0));
        assert_eq!(saved.notes.cavities.len(), 1);
        let cavity = saved.notes.cavities[0];
        let total = saved.mesh.positions.len() as u32 / 9;
        // The wall is the last run of triangles.
        assert_eq!(cavity.start + cavity.count, total);
        assert!(cavity.volume > 3000.0, "{}", cavity.volume);

        // Opened again, kept as it is: the same run, at twice the size eight times the volume.
        let again = Edits {
            cavities: vec![(cavity, false)],
            scale: [2.0; 3],
            ..Default::default()
        };
        let kept = apply(&saved.mesh, &again);
        assert_eq!(kept.notes.cavities.len(), 1);
        assert_eq!(kept.notes.cavities[0].count, cavity.count);
        assert!((kept.notes.cavities[0].volume - cavity.volume * 8.0).abs() < 1e-6);

        // Filled: the wall is gone and so is the cavity.
        let filled = Edits {
            cavities: vec![(cavity, true)],
            scale: [1.0; 3],
            ..Default::default()
        };
        let solid = apply(&saved.mesh, &filled);
        assert!(solid.notes.cavities.is_empty());
        assert_eq!(solid.mesh.positions.len() as u32 / 9, cavity.start);
    }

    #[test]
    fn a_hole_reaching_no_cavity_is_left_uncut() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 20.0, false);
        let mut tris = triangles(&mesh);
        let hole = Hole {
            at: [10.0, 10.0, 20.0],
            dir: [0.0, 0.0, -1.0],
            length: 2.5,
            diameter: 4.0,
        };
        let mut tags = vec![SOLID; tris.len()];
        assert_eq!(cut_holes(&mut tris, &mut tags, &[hole]), 1);
        assert_eq!(tris.len(), triangles(&mesh).len());
    }

    #[test]
    fn placing_turns_scales_and_rests_on_the_bed() {
        let mut tris = vec![[[0.0, 0.0, 5.0], [10.0, 0.0, 5.0], [0.0, 20.0, 5.0]]];
        place(&mut tris, [2.0, 1.0, 1.0], [0.0, 0.0, 90.0]);
        // 20 wide by 20 deep after scaling, then a quarter turn: centred, on z = 0.
        let xs: Vec<f32> = tris[0].iter().map(|v| v[0]).collect();
        let ys: Vec<f32> = tris[0].iter().map(|v| v[1]).collect();
        assert!(
            (xs.iter().cloned().fold(f32::MIN, f32::max) - 10.0).abs() < 1e-4,
            "{xs:?}"
        );
        assert!(
            (ys.iter().cloned().fold(f32::MIN, f32::max) - 10.0).abs() < 1e-4,
            "{ys:?}"
        );
        assert!(tris[0].iter().all(|v| v[2].abs() < 1e-5));
    }

    #[test]
    fn written_files_read_back() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 10.0, false);
        let count = mesh.positions.len() / 9;
        let bytes = write_stl(&mesh);
        let stl = crate::mesh::stl::parse(&bytes).unwrap();
        assert_eq!(stl.as_source().triangle_count(), count);
        let threemf = crate::mesh::threemf::parse(&write_3mf(&mesh)).unwrap();
        assert_eq!(threemf.mesh.triangle_count(), count);
        let obj = crate::mesh::obj::parse(&write_obj(&mesh)).unwrap();
        assert_eq!(obj.triangle_count(), count);
        // Back Z up, as written.
        let mut z = f32::MIN;
        obj.for_each_triangle(&mut |t| z = z.max(t[0][2]));
        assert!((z - 10.0).abs() < 1e-4, "{z}");
    }

    #[test]
    fn cut_pieces_are_scaled_and_laid_out_in_a_row() {
        let mut mesh = Mesh::default();
        cube(&mut mesh, 0.0, 10.0, false);
        let edits = Edits {
            scale: [2.0, 1.0, 1.0],
            ..Edits::default()
        };
        // A plane square to X through the middle of the file's cube.
        let cut = crate::cut::Cut {
            origin: [5.0, 5.0, 5.0],
            normal: [1.0, 0.0, 0.0],
            radius: 100.0,
            connector: crate::cut::Connector {
                shape: crate::cut::Shape::None,
                diameter: 4.0,
                length: 3.0,
                side: crate::cut::PinSide::Smaller,
                pair: false,
                at: None,
            },
        };
        let mut parts = parts(&mesh, &edits, &[cut], crate::cut::Fit::default());
        assert_eq!(parts.pieces.len(), 2);
        // Scaled to 20 mm along X, each half is 10 by 10 by 10.
        for p in &parts.pieces {
            assert!((crate::cut::volume(p) - 1000.0).abs() < 0.1);
        }
        lay_out(&mut parts.pieces, [0.0; 3], true);
        let xs: Vec<f32> = parts.pieces.iter().flatten().flatten().map(|v| v[0]).collect();
        let (lo, hi) = xs
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), &x| (l.min(x), h.max(x)));
        assert!(
            (hi - lo - 25.0).abs() < 1e-3 && (hi + lo).abs() < 1e-3,
            "{lo} {hi}"
        );
        let meshes: Vec<Mesh> = parts
            .pieces
            .iter()
            .map(|p| {
                let mut m = Mesh::default();
                p.iter().for_each(|t| m.push(t));
                m
            })
            .collect();
        let bytes = write_3mf_objects(&meshes.iter().collect::<Vec<_>>(), Some("Cube"));
        let back = crate::mesh::threemf::parse(&bytes).unwrap();
        assert_eq!(
            back.mesh.triangle_count(),
            parts.pieces.iter().map(Vec::len).sum::<usize>()
        );
    }
}
