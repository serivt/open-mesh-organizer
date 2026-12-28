//! Segmentation preview: splits a model into parts of different thickness, like
//! the arms, legs and tail of a figure off its body. Purely geometric, no names;
//! the model itself is never changed.
//!
//! How: the inside of the model is found on a voxel grid (see `voxel`). Each inside
//! point gets its local thickness: the radius of the largest ball that fits inside
//! the model and covers it. Thickness is smooth within a part and jumps where a thin
//! part leaves a thick one (an arm at the shoulder), so neighbouring points join
//! while their thickness is alike, as set by the sensitivity. Tiny parts join the
//! neighbour they touch most. Each triangle then takes the part most inside points
//! around it vote for, weighted by their distance: the weights change smoothly from
//! one triangle to the next, so borders come out as smooth curves rather than the
//! grid's steps. A last pass over neighbouring triangles clears stray specks.
//! Separate shells always come out as separate parts.
//!
//! With `creases`, the surface is cut instead where it folds inwards, like the base
//! of a flame on a tail: each triangle is turned to face out (from the grid, since
//! the file's winding cannot be trusted), the bend across each edge is measured,
//! concave folds sharper than the sensitivity allows become cuts, and the surface
//! between them makes the parts.

use rayon::prelude::*;

use crate::mesh::{Triangle, TriangleSource, Vec3};
use crate::voxel::{Grid, distances, flood_outside};

/// Grid points used: segmentation follows the overall shape, so a coarse grid will do.
const MAX_POINTS: f64 = 600_000.0;
/// Parts smaller than this share of the model join a neighbour.
const MIN_SHARE: f64 = 0.005;
/// Grid layers per parallel task when spreading the balls.
const SLAB: usize = 8;
/// Reach of a triangle's vote, in grid steps; wider gives rounder borders.
const VOTE_REACH: f32 = 2.5;
/// Rounds of the majority filter that clears specks on the surface.
const SPECK_ROUNDS: usize = 4;
/// Share of the surface, the most folded, that becomes cuts at sensitivity 0 and at
/// 1; values between follow a geometric scale. Relative to the model, since how
/// folded a surface gets varies a lot with its detail.
const FOLD_SHARE: (f32, f32) = (0.01, 0.2);
/// Least fold that can cut, as bend per mm times the model's radius: keeps convex
/// and gently curved models whole.
const FOLD_FLOOR: f32 = 2.0;
/// Rings of neighbours a triangle whose sides the grid cannot tell apart (in a tight
/// concave fold, or a thin wall) may take its facing from, through the winding.
const FACING_RINGS: usize = 4;
/// No part at this grid point.
const NONE: u32 = u32::MAX;
/// Stands for "no outside point anywhere" in the squared distance transform.
const FAR: f32 = 1e20;

#[derive(Debug, Clone, PartialEq)]
pub struct Segments {
    /// Part of each triangle of the model, in the order the model hands them out.
    pub labels: Vec<u16>,
    /// Largest first; a label is an index in this list.
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    /// In mm³ (estimated from the grid).
    pub volume: f64,
    pub triangles: usize,
}

/// Splits `src` into parts by thickness, or at its concave folds with `creases`.
/// `sensitivity` runs from 0 (one part per shell, or only the sharpest folds) to 1
/// (a cut at nearly every change). With `clean`, every part is one piece of surface
/// and every two parts meet along a single border (see `clean_borders`).
pub fn segment(src: &dyn TriangleSource, sensitivity: f32, creases: bool, clean: bool) -> Segments {
    let mut tris: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(*t));
    if tris.is_empty() {
        return Segments {
            labels: Vec::new(),
            parts: Vec::new(),
        };
    }
    let ratio = sensitivity.clamp(0.0, 1.0);

    let grid = Grid::around(&tris, 0.0, MAX_POINTS);
    let dist = distances(&tris, &grid, 2.0 * grid.step);
    let outside = flood_outside(&dist, &grid);
    let surface = Surface::weld(&tris);

    let (labels, tri_labels, count) = if creases {
        let (tri_labels, count) = fold_parts(&tris, &surface, &outside, &grid, ratio);
        (Vec::new(), smooth(&surface, tri_labels), count)
    } else {
        let depth = thickness(&outside, &grid);
        let local = local_thickness(&depth, &outside, &grid);
        let (mut labels, count) = regions(&local, &outside, &grid, ratio);
        spread(&mut labels, &grid);
        let tri_labels: Vec<u32> = tris
            .par_iter()
            .map(|t| vote(centre(t), &labels, &outside, &grid))
            .collect();
        (labels, smooth(&surface, tri_labels), count)
    };
    let (labels, tri_labels) = if clean {
        (Vec::new(), clean_borders(&surface, tri_labels))
    } else {
        (labels, tri_labels)
    };
    // Parts found on the surface give the inside to the nearest surface, for the volumes.
    let labels = if labels.is_empty() {
        inside_from_surface(&tris, &tri_labels, &grid)
    } else {
        labels
    };

    let cells = (grid.step as f64).powi(3);
    let mut parts = vec![
        Part {
            volume: 0.0,
            triangles: 0
        };
        count
    ];
    for (l, out) in labels.iter().zip(&outside) {
        if !out && *l != NONE {
            parts[*l as usize].volume += cells;
        }
    }
    for &l in &tri_labels {
        if l != NONE {
            parts[l as usize].triangles += 1;
        }
    }
    // Specks of parts, nearly empty, join a part beside them.
    let mut joined = absorb_tiny(&tris, &surface, &tri_labels, &parts);
    let mut tri_labels = tri_labels;
    for l in tri_labels.iter_mut().filter(|l| **l != NONE) {
        *l = joined.find(*l);
    }
    for p in 0..count {
        let root = joined.find(p as u32) as usize;
        if root != p {
            let gone = std::mem::replace(
                &mut parts[p],
                Part {
                    volume: 0.0,
                    triangles: 0,
                },
            );
            parts[root].volume += gone.volume;
            parts[root].triangles += gone.triangles;
        }
    }
    // Number the parts that got triangles, largest first.
    let mut order: Vec<usize> = (0..count).filter(|&p| parts[p].triangles > 0).collect();
    order.sort_by(|&a, &b| parts[b].volume.total_cmp(&parts[a].volume));
    order.truncate(u16::MAX as usize);
    let mut renumber = vec![0u16; count];
    for (new, &old) in order.iter().enumerate() {
        renumber[old] = new as u16;
    }
    Segments {
        labels: tri_labels
            .iter()
            .map(|&l| if l == NONE { 0 } else { renumber[l as usize] })
            .collect(),
        parts: order.iter().map(|&p| parts[p]).collect(),
    }
}

/// Each grid point takes the part of the nearest triangle (seeded at the triangles'
/// centres, then spread), so the inside splits like the surface does.
fn inside_from_surface(tris: &[Triangle], labels: &[u32], grid: &Grid) -> Vec<u32> {
    let mut inside = vec![NONE; grid.len()];
    for (t, &l) in tris.iter().zip(labels) {
        let i = nearest_point(centre(t), grid);
        if inside[i] == NONE {
            inside[i] = l;
        }
    }
    spread(&mut inside, grid);
    inside
}

/// Volume in mm³ of each part when the surface is labelled by hand (`labels`, one
/// per triangle): the inside goes to the nearest painted surface. Indexed by label.
pub fn part_volumes(src: &dyn TriangleSource, labels: &[u16]) -> Vec<f64> {
    let mut tris: Vec<Triangle> = Vec::with_capacity(src.triangle_count());
    src.for_each_triangle(&mut |t| tris.push(*t));
    let count = labels.iter().copied().max().map_or(0, |m| m as usize + 1);
    if tris.is_empty() || labels.len() != tris.len() {
        return vec![0.0; count];
    }
    let grid = Grid::around(&tris, 0.0, MAX_POINTS);
    let dist = distances(&tris, &grid, 2.0 * grid.step);
    let outside = flood_outside(&dist, &grid);
    let labels: Vec<u32> = labels.iter().map(|&l| u32::from(l)).collect();
    let inside = inside_from_surface(&tris, &labels, &grid);
    let cells = (grid.step as f64).powi(3);
    let mut volumes = vec![0.0; count];
    for (l, out) in inside.iter().zip(&outside) {
        if !out && *l != NONE {
            volumes[*l as usize] += cells;
        }
    }
    volumes
}

/// Distance in grid steps from every inside point to the nearest outside one: the
/// exact Euclidean transform, one axis at a time (Felzenszwalb and Huttenlocher).
fn thickness(outside: &[bool], grid: &Grid) -> Vec<f32> {
    let [nx, ny, nz] = grid.n;
    let mut d: Vec<f32> = outside.iter().map(|&o| if o { 0.0 } else { FAR }).collect();

    // Along x: rows are contiguous.
    d.par_chunks_mut(nx).for_each(|row| {
        let line = row.to_vec();
        transform(&line, row);
    });
    // Along y: within each z layer.
    d.par_chunks_mut(nx * ny).for_each(|layer| {
        let mut line = vec![0.0; ny];
        let mut out = vec![0.0; ny];
        for x in 0..nx {
            for y in 0..ny {
                line[y] = layer[y * nx + x];
            }
            transform(&line, &mut out);
            for y in 0..ny {
                layer[y * nx + x] = out[y];
            }
        }
    });
    // Along z: lines cross the layers, so gather them per row and write back.
    let columns: Vec<Vec<f32>> = (0..ny)
        .into_par_iter()
        .map(|y| {
            let mut line = vec![0.0; nz];
            let mut out = vec![0.0; nx * nz];
            for x in 0..nx {
                for z in 0..nz {
                    line[z] = d[(z * ny + y) * nx + x];
                }
                transform(&line, &mut out[x * nz..(x + 1) * nz]);
            }
            out
        })
        .collect();
    for (y, column) in columns.iter().enumerate() {
        for x in 0..nx {
            for z in 0..nz {
                d[(z * ny + y) * nx + x] = column[x * nz + z];
            }
        }
    }
    d.par_iter_mut().for_each(|v| *v = v.sqrt());
    d
}

/// One-dimensional squared distance transform of `f` into `out`, by the lower
/// envelope of the parabolas rooted at each sample.
fn transform(f: &[f32], out: &mut [f32]) {
    let n = f.len();
    let mut v = vec![0usize; n];
    let mut z = vec![0f32; n + 1];
    let mut k = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    let cross = |q: usize, p: usize| {
        let (q, p) = (q as f32, p as f32);
        ((f[q as usize] + q * q) - (f[p as usize] + p * p)) / (2.0 * q - 2.0 * p)
    };
    for q in 1..n {
        let mut s = cross(q, v[k]);
        while s <= z[k] {
            k -= 1;
            s = cross(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f32::INFINITY;
    }
    k = 0;
    for (q, slot) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let dq = q as f32 - v[k] as f32;
        *slot = dq * dq + f[v[k]];
    }
}

/// Local thickness of every inside point, in grid steps: the radius of the largest
/// inscribed ball covering it (Hildebrand and Rüegsegger). The balls come from the
/// points whose ball no neighbour's ball contains.
fn local_thickness(depth: &[f32], outside: &[bool], grid: &Grid) -> Vec<f32> {
    let [nx, ny, nz] = grid.n;
    let at = |i: usize| (i % nx, (i / nx) % ny, i / (nx * ny));
    let centers: Vec<(u32, f32)> = (0..depth.len())
        .into_par_iter()
        .filter_map(|i| {
            if outside[i] {
                return None;
            }
            let r = depth[i];
            let (x, y, z) = at(i);
            for dz in -1isize..=1 {
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let (qx, qy, qz) = (x as isize + dx, y as isize + dy, z as isize + dz);
                        if (dx, dy, dz) == (0, 0, 0)
                            || qx < 0
                            || qy < 0
                            || qz < 0
                            || qx >= nx as isize
                            || qy >= ny as isize
                            || qz >= nz as isize
                        {
                            continue;
                        }
                        let step = ((dx * dx + dy * dy + dz * dz) as f32).sqrt();
                        if depth[grid.index(qx as usize, qy as usize, qz as usize)] >= r + step {
                            return None;
                        }
                    }
                }
            }
            Some((i as u32, r))
        })
        .collect();

    let slabs = nz.div_ceil(SLAB);
    let mut buckets: Vec<Vec<(u32, f32)>> = vec![Vec::new(); slabs];
    for &(i, r) in &centers {
        let (_, _, z) = at(i as usize);
        let lo = (z as f32 - r).ceil().max(0.0) as usize;
        let hi = ((z as f32 + r).floor() as usize).min(nz - 1);
        for bucket in &mut buckets[lo / SLAB..=hi / SLAB] {
            bucket.push((i, r));
        }
    }

    let mut local = vec![0f32; depth.len()];
    local
        .par_chunks_mut(nx * ny * SLAB)
        .zip(&buckets)
        .enumerate()
        .for_each(|(s, (chunk, bucket))| {
            let first = s * SLAB;
            let layers = chunk.len() / (nx * ny);
            for &(i, r) in bucket {
                let (cx, cy, cz) = at(i as usize);
                let r2 = r * r;
                let reach = r.ceil() as isize;
                for z in (cz as isize - reach).max(first as isize)
                    ..=(cz as isize + reach).min((first + layers) as isize - 1)
                {
                    let dz = z - cz as isize;
                    for y in (cy as isize - reach).max(0)..=(cy as isize + reach).min(ny as isize - 1) {
                        let dy = y - cy as isize;
                        let left = r2 - (dz * dz + dy * dy) as f32;
                        if left <= 0.0 {
                            continue;
                        }
                        let w = left.sqrt();
                        let x0 = (cx as f32 - w).ceil().max(0.0) as usize;
                        let x1 = ((cx as f32 + w).floor() as usize).min(nx - 1);
                        let row = ((z as usize - first) * ny + y as usize) * nx;
                        for x in x0..=x1 {
                            let g = (z as usize * ny + y as usize) * nx + x;
                            let slot = &mut chunk[row + x];
                            if !outside[g] && *slot < r {
                                *slot = r;
                            }
                        }
                    }
                }
            }
        });
    local
}

/// Grows parts from the thickest points down: a point joins a neighbouring part
/// when it is at least `ratio` of that part's thickest point, else it starts a part
/// of its own; parts that meet merge when their thickest points are alike. Comparing
/// against the whole part, not the next point, keeps a slow taper from joining a thin
/// part to a thick one. Then parts under `MIN_SHARE` of the model join the neighbour
/// they touch most. Returns the part of each inside point (or `NONE`) and how many
/// there are.
fn regions(local: &[f32], outside: &[bool], grid: &Grid, ratio: f32) -> (Vec<u32>, usize) {
    let [nx, ny, nz] = grid.n;
    let mut order: Vec<u32> = (0..local.len() as u32)
        .filter(|&i| !outside[i as usize])
        .collect();
    order.par_sort_unstable_by(|&a, &b| local[b as usize].total_cmp(&local[a as usize]));

    let mut grown = vec![NONE; local.len()];
    let mut growing = Sets::new(0);
    let mut peak: Vec<f32> = Vec::new();
    let mut around: Vec<u32> = Vec::with_capacity(6);
    for &i in &order {
        let i = i as usize;
        let t = local[i];
        let (x, y, z) = (i % nx, (i / nx) % ny, i / (nx * ny));
        around.clear();
        let steps = [
            (x > 0).then(|| i - 1),
            (x + 1 < nx).then(|| i + 1),
            (y > 0).then(|| i - nx),
            (y + 1 < ny).then(|| i + nx),
            (z > 0).then(|| i - nx * ny),
            (z + 1 < nz).then(|| i + nx * ny),
        ];
        for j in steps.into_iter().flatten() {
            if grown[j] != NONE {
                let root = growing.find(grown[j]);
                if !around.contains(&root) {
                    around.push(root);
                }
            }
        }
        around.sort_by(|&a, &b| peak[b as usize].total_cmp(&peak[a as usize]));
        let Some(&home) = around.iter().find(|&&r| t >= ratio * peak[r as usize]) else {
            grown[i] = growing.add();
            peak.push(t);
            continue;
        };
        let mut home = home;
        for &other in &around {
            let (a, b) = (peak[home as usize], peak[other as usize]);
            if other != home && a.min(b) >= ratio * a.max(b) {
                let keep = growing.union(home, other);
                peak[keep as usize] = a.max(b);
                home = keep;
            }
        }
        grown[i] = home;
    }

    let mut points = growing;
    let labels_of = |i: usize, points: &mut Sets| {
        if grown[i] == NONE {
            NONE
        } else {
            points.find(grown[i])
        }
    };

    // Number the regions and count how much they touch each other.
    let mut labels = vec![NONE; local.len()];
    let mut ids = std::collections::HashMap::new();
    let mut size: Vec<usize> = Vec::new();
    for i in 0..local.len() {
        if outside[i] {
            continue;
        }
        let root = labels_of(i, &mut points);
        let id = *ids.entry(root).or_insert_with(|| {
            size.push(0);
            size.len() as u32 - 1
        });
        labels[i] = id;
        size[id as usize] += 1;
    }
    let count = size.len();
    let mut touching: Vec<std::collections::HashMap<u32, usize>> = vec![Default::default(); count];
    for i in 0..local.len() {
        let a = labels[i];
        if a == NONE {
            continue;
        }
        let (x, y, z) = (i % nx, (i / nx) % ny, i / (nx * ny));
        for (ok, j) in [
            (x + 1 < nx, i + 1),
            (y + 1 < ny, i + nx),
            (z + 1 < nz, i + nx * ny),
        ] {
            let b = if ok { labels[j] } else { NONE };
            if b != NONE && b != a {
                *touching[a as usize].entry(b).or_default() += 1;
                *touching[b as usize].entry(a).or_default() += 1;
            }
        }
    }

    let sizes: Vec<f64> = size.iter().map(|&n| n as f64).collect();
    let mut parts = merge_small(sizes, touching);

    for l in labels.iter_mut().filter(|l| **l != NONE) {
        *l = parts.find(*l);
    }
    (labels, count)
}

/// Gives the outside points the part of the nearest inside one, so triangles on the
/// surface find a part whichever side of it their nearest grid point falls.
fn spread(labels: &mut [u32], grid: &Grid) {
    let [nx, ny, nz] = grid.n;
    let mut queue: std::collections::VecDeque<usize> =
        (0..labels.len()).filter(|&i| labels[i] != NONE).collect();
    while let Some(i) = queue.pop_front() {
        let (x, y, z) = (i % nx, (i / nx) % ny, i / (nx * ny));
        let steps = [
            (x > 0).then(|| i - 1),
            (x + 1 < nx).then(|| i + 1),
            (y > 0).then(|| i - nx),
            (y + 1 < ny).then(|| i + nx),
            (z > 0).then(|| i - nx * ny),
            (z + 1 < nz).then(|| i + nx * ny),
        ];
        for j in steps.into_iter().flatten() {
            if labels[j] == NONE {
                labels[j] = labels[i];
                queue.push_back(j);
            }
        }
    }
}

/// Parts under `MIN_SHARE` of the whole (by `size`) join the neighbour they touch
/// most (`touching` counts shared faces or edges), smallest first, until none is left.
fn merge_small(mut size: Vec<f64>, mut touching: Vec<std::collections::HashMap<u32, usize>>) -> Sets {
    let count = size.len();
    let total: f64 = size.iter().sum();
    let min = MIN_SHARE * total;
    let mut parts = Sets::new(count);
    loop {
        let mut order: Vec<u32> = (0..count as u32)
            .filter(|&p| parts.find(p) == p && size[p as usize] < min)
            .collect();
        order.sort_by(|&a, &b| size[a as usize].total_cmp(&size[b as usize]));
        let mut merged = false;
        for p in order {
            if parts.find(p) != p || size[p as usize] >= min {
                continue;
            }
            let mut contact: std::collections::HashMap<u32, usize> = Default::default();
            for (&other, &n) in &touching[p as usize] {
                let other = parts.find(other);
                if other != p {
                    *contact.entry(other).or_default() += n;
                }
            }
            let Some((&into, _)) = contact.iter().max_by_key(|&(&o, &n)| (n, std::cmp::Reverse(o))) else {
                continue;
            };
            let keep = parts.union(into, p);
            let gone = if keep == into { p } else { into };
            size[keep as usize] += size[gone as usize];
            size[gone as usize] = 0.0;
            let moved = std::mem::take(&mut touching[gone as usize]);
            for (other, n) in moved {
                *touching[keep as usize].entry(other).or_default() += n;
            }
            merged = true;
        }
        if !merged {
            break;
        }
    }
    parts
}

/// The part the inside grid points within `VOTE_REACH` of `p` vote for, each with
/// a Gaussian weight of its distance; the nearest labelled point when none is inside.
fn vote(p: Vec3, labels: &[u32], outside: &[bool], grid: &Grid) -> u32 {
    let at = [0, 1, 2].map(|a| (p[a] - grid.origin[a]) / grid.step);
    let reach = VOTE_REACH.ceil() as isize;
    let sigma2 = 2.0 * (VOTE_REACH / 2.0) * (VOTE_REACH / 2.0);
    let mut votes: Vec<(u32, f32)> = Vec::with_capacity(4);
    let mut nearest = (f32::INFINITY, NONE);
    let base = at.map(|c| c.round() as isize);
    for dz in -reach..=reach {
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let q = [base[0] + dx, base[1] + dy, base[2] + dz];
                if (0..3).any(|a| q[a] < 0 || q[a] >= grid.n[a] as isize) {
                    continue;
                }
                let i = grid.index(q[0] as usize, q[1] as usize, q[2] as usize);
                let l = labels[i];
                if l == NONE {
                    continue;
                }
                let d2: f32 = (0..3).map(|a| (q[a] as f32 - at[a]).powi(2)).sum();
                if d2 < nearest.0 {
                    nearest = (d2, l);
                }
                if outside[i] || d2 > VOTE_REACH * VOTE_REACH {
                    continue;
                }
                let w = (-d2 / sigma2).exp();
                match votes.iter_mut().find(|(label, _)| *label == l) {
                    Some((_, weight)) => *weight += w,
                    None => votes.push((l, w)),
                }
            }
        }
    }
    votes
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or(nearest.1, |(l, _)| l)
}

/// Clears stray specks on the surface: a few times over, each triangle takes the
/// part most of the triangles around it (sharing a corner) have.
fn smooth(surface: &Surface, mut labels: Vec<u32>) -> Vec<u32> {
    let Surface { corners, around, .. } = surface;
    for _ in 0..SPECK_ROUNDS {
        let next: Vec<u32> = (0..labels.len())
            .into_par_iter()
            .map(|t| {
                let own = labels[t];
                let mut votes: Vec<(u32, u32)> = Vec::with_capacity(8);
                for &v in &corners[t] {
                    for &n in &around[v as usize] {
                        let l = labels[n as usize];
                        match votes.iter_mut().find(|(label, _)| *label == l) {
                            Some((_, count)) => *count += 1,
                            None => votes.push((l, 1)),
                        }
                    }
                }
                // Ties keep the triangle's own part, so borders do not wander.
                let own_votes = votes.iter().find(|(l, _)| *l == own).map_or(0, |v| v.1);
                votes
                    .into_iter()
                    .filter(|&(_, count)| count > own_votes)
                    .max_by_key(|&(l, count)| (count, std::cmp::Reverse(l)))
                    .map_or(own, |(l, _)| l)
            })
            .collect();
        if next == labels {
            break;
        }
        labels = next;
    }
    labels
}

/// Triangles with their coinciding corners welded: who shares a corner or an edge.
pub(crate) struct Surface {
    /// The welded corners of each triangle.
    pub corners: Vec<[u32; 3]>,
    /// Where each welded corner is.
    pub points: Vec<Vec3>,
    /// The triangles around each corner.
    pub around: Vec<Vec<u32>>,
    /// The triangles across each triangle's edges.
    pub across: Vec<Vec<u32>>,
    /// Edges shared by exactly two triangles: the two corners and the two triangles.
    pub seams: Vec<[u32; 4]>,
}

impl Surface {
    pub fn weld(tris: &[Triangle]) -> Surface {
        let mut ids: std::collections::HashMap<[i64; 3], u32> = std::collections::HashMap::new();
        let mut points: Vec<Vec3> = Vec::new();
        let corners: Vec<[u32; 3]> = tris
            .iter()
            .map(|t| {
                t.map(|v| {
                    let key = v.map(|c| (c as f64 * 1e4).round() as i64);
                    let next = ids.len() as u32;
                    *ids.entry(key).or_insert_with(|| {
                        points.push(v);
                        next
                    })
                })
            })
            .collect();
        let mut around: Vec<Vec<u32>> = vec![Vec::new(); ids.len()];
        let mut edges: std::collections::HashMap<(u32, u32), Vec<u32>> = Default::default();
        for (t, c) in corners.iter().enumerate() {
            for k in 0..3 {
                around[c[k] as usize].push(t as u32);
                let (a, b) = (c[k], c[(k + 1) % 3]);
                if a != b {
                    edges.entry((a.min(b), a.max(b))).or_default().push(t as u32);
                }
            }
        }
        let mut across: Vec<Vec<u32>> = vec![Vec::new(); tris.len()];
        let mut seams: Vec<[u32; 4]> = edges
            .iter()
            .filter(|(_, shared)| shared.len() == 2)
            .map(|(&(a, b), shared)| [a, b, shared[0], shared[1]])
            .collect();
        // Hash maps iterate in a different order on every run; sorted, the same
        // model always splits the same way.
        seams.sort_unstable();
        for shared in edges.values() {
            for &a in shared {
                for &b in shared {
                    if a != b {
                        across[a as usize].push(b);
                    }
                }
            }
        }
        across.par_iter_mut().for_each(|a| a.sort_unstable());
        Surface {
            corners,
            points,
            around,
            across,
            seams,
        }
    }
}

fn centre(t: &Triangle) -> Vec3 {
    [0, 1, 2].map(|a| (t[0][a] + t[1][a] + t[2][a]) / 3.0)
}

fn nearest_point(p: Vec3, grid: &Grid) -> usize {
    let [x, y, z] = [0, 1, 2]
        .map(|a| (((p[a] - grid.origin[a]) / grid.step).round().max(0.0) as usize).min(grid.n[a] - 1));
    grid.index(x, y, z)
}

/// The triangle's normal turned to face out of the model, judged by which side of
/// it the grid says is outside; zero when both sides look alike (thin walls).
fn outward(t: &Triangle, outside: &[bool], grid: &Grid) -> Vec3 {
    let e1 = [0, 1, 2].map(|a| t[1][a] - t[0][a]);
    let e2 = [0, 1, 2].map(|a| t[2][a] - t[0][a]);
    let n = [
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if len == 0.0 {
        return [0.0; 3];
    }
    let n = n.map(|c| c / len);
    let c = centre(t);
    let probe =
        |sign: f32| outside[nearest_point([0, 1, 2].map(|a| c[a] + sign * n[a] * 1.5 * grid.step), grid)];
    match (probe(1.0), probe(-1.0)) {
        (true, false) => n,
        (false, true) => n.map(|c| -c),
        _ => [0.0; 3],
    }
}

/// Facing for the triangles `outward` could not orient, carried from the triangles
/// around them that it could, up to `FACING_RINGS` away: across a shared edge, two
/// triangles wound alike run along it in opposite directions. In a tight concave
/// fold the probes of the triangles at its foot land beside the other wall, so
/// without this the fold would vanish or not depending on how the grid falls.
fn carry_facing(tris: &[Triangle], surface: &Surface, mut normals: Vec<Vec3>) -> Vec<Vec3> {
    let raw = |t: usize| -> Option<Vec3> {
        let [a, b, c] = tris[t];
        let (e1, e2) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        (len > 0.0).then(|| n.map(|v| v / len))
    };
    // Whether each triangle faces out as wound (+1), against it (-1), or is not known.
    let mut sign: Vec<i8> = (0..tris.len())
        .map(|t| match raw(t) {
            Some(n) if normals[t] != [0.0; 3] => {
                if n[0] * normals[t][0] + n[1] * normals[t][1] + n[2] * normals[t][2] > 0.0 {
                    1
                } else {
                    -1
                }
            }
            _ => 0,
        })
        .collect();
    let mut front: Vec<u32> = (0..tris.len() as u32)
        .filter(|&t| {
            sign[t as usize] != 0 && surface.across[t as usize].iter().any(|&o| sign[o as usize] == 0)
        })
        .collect();
    for _ in 0..FACING_RINGS {
        let mut next = Vec::new();
        for &t in &front {
            let c = surface.corners[t as usize];
            for &o in &surface.across[t as usize] {
                if sign[o as usize] != 0 {
                    continue;
                }
                let Some(n) = raw(o as usize) else { continue };
                let d = surface.corners[o as usize];
                // The edge they share, as `t` runs along it, and whether `o` runs back.
                let Some(k) = (0..3).find(|&k| d.contains(&c[k]) && d.contains(&c[(k + 1) % 3])) else {
                    continue;
                };
                let (a, b) = (c[k], c[(k + 1) % 3]);
                let back = (0..3).any(|j| d[j] == b && d[(j + 1) % 3] == a);
                let s = if back { sign[t as usize] } else { -sign[t as usize] };
                sign[o as usize] = s;
                normals[o as usize] = n.map(|v| v * s as f32);
                next.push(o);
            }
        }
        next.sort_unstable();
        front = next;
    }
    normals
}

/// Parts of the surface between its concave folds. The bend of each triangle is the
/// mean, over its edges, of the angle to the triangle across divided by the distance
/// between their centres: positive where the surface folds inwards. It is averaged
/// over a few rings of neighbours. The surface is flooded from its least bent points
/// into basins, and neighbouring basins merge, weakest border first, while the mean
/// bend along their border stays under the fold of the most folded share of the
/// surface (set by the sensitivity).
fn fold_parts(
    tris: &[Triangle],
    surface: &Surface,
    outside: &[bool],
    grid: &Grid,
    sensitivity: f32,
) -> (Vec<u32>, usize) {
    let normals: Vec<Vec3> = tris.par_iter().map(|t| outward(t, outside, grid)).collect();
    let normals = carry_facing(tris, surface, normals);
    let centres: Vec<Vec3> = tris.iter().map(centre).collect();
    let dot = |a: Vec3, b: Vec3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let gap = |a: Vec3, b: Vec3| [b[0] - a[0], b[1] - a[1], b[2] - a[2]];

    let mut bend: Vec<f32> = (0..tris.len())
        .into_par_iter()
        .map(|t| {
            let n = normals[t];
            if n == [0.0; 3] {
                return 0.0;
            }
            let (mut sum, mut k) = (0.0, 0);
            for &o in &surface.across[t] {
                let m = normals[o as usize];
                if m == [0.0; 3] {
                    continue;
                }
                let g = gap(centres[t], centres[o as usize]);
                let d = dot(g, g).sqrt().max(1e-6);
                let angle = dot(n, m).clamp(-1.0, 1.0).acos();
                // Inwards when the other triangle rises in front of this one.
                sum += if dot(n, g) > 0.0 { angle } else { -angle } / d;
                k += 1;
            }
            if k == 0 { 0.0 } else { sum / k as f32 }
        })
        .collect();

    // Average over neighbours, about one grid step around.
    let edge: f64 = tris
        .iter()
        .map(|t| {
            let g = gap(t[0], t[1]);
            (dot(g, g) as f64).sqrt()
        })
        .sum::<f64>()
        / tris.len() as f64;
    let rounds = ((grid.step as f64 / edge.max(1e-6)).round() as usize).clamp(1, 12);
    for _ in 0..rounds {
        bend = (0..tris.len())
            .into_par_iter()
            .map(|t| {
                let (mut sum, mut k) = (bend[t], 1);
                for &v in &surface.corners[t] {
                    for &o in &surface.around[v as usize] {
                        sum += bend[o as usize];
                        k += 1;
                    }
                }
                sum / k as f32
            })
            .collect();
    }

    let area: f64 = tris
        .iter()
        .map(|t| {
            let (a, b) = (gap(t[0], t[1]), gap(t[0], t[2]));
            let c = [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ];
            (dot(c, c) as f64).sqrt() / 2.0
        })
        .sum();
    let radius = (area / (4.0 * std::f64::consts::PI)).sqrt() as f32;
    let (few, many) = FOLD_SHARE;
    let share = few * (many / few).powf(sensitivity);
    let mut sorted: Vec<f32> = bend.iter().map(|&b| b * radius).collect();
    sorted.par_sort_unstable_by(|a, b| a.total_cmp(b));
    let at = ((sorted.len() - 1) as f32 * (1.0 - share)) as usize;
    let limit = sorted[at].max(FOLD_FLOOR) / radius;

    // Flood the surface from its least bent points: one basin per valley.
    let mut order: Vec<u32> = (0..tris.len() as u32).collect();
    order.par_sort_unstable_by(|&a, &b| bend[a as usize].total_cmp(&bend[b as usize]));
    let mut labels = vec![NONE; tris.len()];
    let mut count = 0u32;
    for &t in &order {
        let joined = surface.across[t as usize]
            .iter()
            .map(|&o| labels[o as usize])
            .find(|&l| l != NONE);
        labels[t as usize] = joined.unwrap_or_else(|| {
            count += 1;
            count - 1
        });
    }

    // Basins meeting along a weak fold merge, the weakest first: a border is kept
    // only where it is folded on average, so a gap here and there does not undo it.
    let count = count as usize;
    let mut borders: Vec<std::collections::HashMap<u32, (f32, usize)>> = vec![Default::default(); count];
    for (t, others) in surface.across.iter().enumerate() {
        for &o in others {
            let (a, b) = (labels[t], labels[o as usize]);
            if a != b {
                let e = borders[a as usize].entry(b).or_default();
                e.0 += (bend[t] + bend[o as usize]) / 2.0;
                e.1 += 1;
            }
        }
    }
    let mut basins = Sets::new(count);
    loop {
        let mut weak: Vec<(f32, u32, u32)> = Vec::new();
        for (a, map) in borders.iter().enumerate() {
            for (&b, &(sum, n)) in map {
                let mean = sum / n as f32;
                if (a as u32) < b && mean < limit {
                    weak.push((mean, a as u32, b));
                }
            }
        }
        if weak.is_empty() {
            break;
        }
        weak.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        let mut touched = vec![false; count];
        for (_, a, b) in weak {
            // Borders of parts merged in this round changed; they wait for the next.
            if touched[a as usize] || touched[b as usize] {
                continue;
            }
            let keep = basins.union(a, b);
            let gone = if keep == a { b } else { a };
            touched[a as usize] = true;
            touched[b as usize] = true;
            let mut moved: Vec<(u32, (f32, usize))> =
                std::mem::take(&mut borders[gone as usize]).into_iter().collect();
            moved.sort_unstable_by_key(|&(other, _)| other);
            for (other, (sum, n)) in moved {
                if other == keep {
                    continue;
                }
                let e = borders[keep as usize].entry(other).or_default();
                e.0 += sum;
                e.1 += n;
                let back = borders[other as usize].remove(&gone).unwrap_or_default();
                let e = borders[other as usize].entry(keep).or_default();
                e.0 += back.0;
                e.1 += back.1;
            }
            borders[keep as usize].remove(&gone);
        }
    }
    for l in labels.iter_mut() {
        *l = basins.find(*l);
    }

    // Tiny parts join the neighbour they share most edges with.
    let mut size = vec![0f64; count];
    for (t, &l) in labels.iter().enumerate() {
        let (a, b) = (gap(tris[t][0], tris[t][1]), gap(tris[t][0], tris[t][2]));
        let c = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        size[l as usize] += (dot(c, c) as f64).sqrt() / 2.0;
    }
    let mut touching: Vec<std::collections::HashMap<u32, usize>> = vec![Default::default(); count];
    for (t, others) in surface.across.iter().enumerate() {
        for &o in others {
            let (a, b) = (labels[t], labels[o as usize]);
            if a != b {
                *touching[a as usize].entry(b).or_default() += 1;
            }
        }
    }
    let mut parts = merge_small(size, touching);
    for l in labels.iter_mut() {
        *l = parts.find(*l);
    }
    (labels, count)
}

/// Makes every part one piece of surface and every two parts meet along a single
/// border, so each part could be cut off along clean openings. Until nothing
/// changes: a part split into islands keeps its largest and gives the others to the
/// neighbour sharing most edges with them (a piece on a separate shell, like an eye
/// set in a head, has nothing to cut and keeps its part); two parts that touch in more than one
/// place (their shared edges fall apart into separate curves, or pinch at a corner)
/// become one. Ties are broken by number, so the result does not depend on hashing.
fn clean_borders(surface: &Surface, mut labels: Vec<u32>) -> Vec<u32> {
    use std::collections::HashMap;
    for _ in 0..64 {
        let mut changed = false;

        // Islands: pieces of a part not joined to its largest piece across edges.
        let mut piece = vec![NONE; labels.len()];
        let mut pieces: Vec<(u32, usize)> = Vec::new();
        let mut stack = Vec::new();
        for start in 0..labels.len() {
            if piece[start] != NONE {
                continue;
            }
            let id = pieces.len() as u32;
            let mut size = 0;
            piece[start] = id;
            stack.push(start as u32);
            while let Some(t) = stack.pop() {
                size += 1;
                for &o in &surface.across[t as usize] {
                    if piece[o as usize] == NONE && labels[o as usize] == labels[start] {
                        piece[o as usize] = id;
                        stack.push(o);
                    }
                }
            }
            pieces.push((labels[start], size));
        }
        let mut largest: HashMap<u32, u32> = HashMap::new();
        for (id, &(label, size)) in pieces.iter().enumerate() {
            let best = largest.entry(label).or_insert(id as u32);
            if pieces[*best as usize].1 < size {
                *best = id as u32;
            }
        }
        // Each stray piece goes to the part it shares most edges with.
        let mut votes: HashMap<u32, HashMap<u32, usize>> = HashMap::new();
        for &[_, _, a, b] in &surface.seams {
            let (pa, pb) = (piece[a as usize], piece[b as usize]);
            if pa == pb {
                continue;
            }
            for (p, other) in [(pa, b), (pb, a)] {
                let (label, _) = pieces[p as usize];
                if largest[&label] != p {
                    *votes
                        .entry(p)
                        .or_default()
                        .entry(labels[other as usize])
                        .or_default() += 1;
                }
            }
        }
        let mut moved: HashMap<u32, u32> = HashMap::new();
        for (p, counts) in votes {
            let own = pieces[p as usize].0;
            if let Some((&to, _)) = counts
                .iter()
                .filter(|(l, _)| **l != own)
                .max_by_key(|&(l, n)| (*n, std::cmp::Reverse(*l)))
            {
                moved.insert(p, to);
            }
        }
        if !moved.is_empty() {
            for t in 0..labels.len() {
                if let Some(&to) = moved.get(&piece[t]) {
                    labels[t] = to;
                }
            }
            continue;
        }

        // Pairs touching in more than one place: their shared edges, joined by
        // shared corners, fall apart into separate curves.
        let mut borders: HashMap<(u32, u32), Vec<[u32; 2]>> = HashMap::new();
        for &[u, v, a, b] in &surface.seams {
            let (la, lb) = (labels[a as usize], labels[b as usize]);
            if la != lb {
                borders.entry((la.min(lb), la.max(lb))).or_default().push([u, v]);
            }
        }
        let mut size: HashMap<u32, usize> = HashMap::new();
        for &l in &labels {
            *size.entry(l).or_default() += 1;
        }
        let mut split: Vec<(u32, u32)> = borders
            .into_iter()
            .filter(|(_, edges)| curves(edges) > 1)
            .map(|(pair, _)| pair)
            .collect();
        // Smallest pairs first, each part merged once per round.
        split.sort_by_key(|&(a, b)| (size[&a].min(size[&b]), a, b));
        let mut merged: HashMap<u32, u32> = HashMap::new();
        for (a, b) in split {
            if merged.contains_key(&a) || merged.contains_key(&b) {
                continue;
            }
            let (keep, gone) = if size[&a] >= size[&b] { (a, b) } else { (b, a) };
            merged.insert(gone, keep);
            merged.insert(keep, keep);
        }
        for l in labels.iter_mut() {
            if let Some(&to) = merged.get(l)
                && to != *l
            {
                *l = to;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    labels
}

/// How many separate curves a set of edges makes, joined where they share a corner;
/// a curve that pinches (three or more of its edges meet at a corner) counts as two.
fn curves(edges: &[[u32; 2]]) -> usize {
    let mut degree: std::collections::HashMap<u32, usize> = Default::default();
    for &[u, v] in edges {
        *degree.entry(u).or_default() += 1;
        *degree.entry(v).or_default() += 1;
    }
    let pinched = degree.values().any(|&d| d > 2);
    let mut parent: std::collections::HashMap<u32, u32> = Default::default();
    fn find(parent: &mut std::collections::HashMap<u32, u32>, mut a: u32) -> u32 {
        while let Some(&p) = parent.get(&a) {
            if p == a {
                break;
            }
            let up = parent.get(&p).copied().unwrap_or(p);
            parent.insert(a, up);
            a = up;
        }
        a
    }
    for &[u, v] in edges {
        parent.entry(u).or_insert(u);
        parent.entry(v).or_insert(v);
        let (ru, rv) = (find(&mut parent, u), find(&mut parent, v));
        if ru != rv {
            parent.insert(ru, rv);
        }
    }
    let keys: Vec<u32> = parent.keys().copied().collect();
    let count = keys.into_iter().filter(|&k| find(&mut parent, k) == k).count();
    if pinched { count.max(2) } else { count }
}

/// Parts under `MIN_SHARE` of the model's volume, smallest first, join the part
/// they share most edges with, or, when they touch none (a speck of a shell set
/// apart, like an eye in a head), the part nearest to them. Returns which part each
/// one ended up in.
fn absorb_tiny(tris: &[Triangle], surface: &Surface, labels: &[u32], parts: &[Part]) -> Sets {
    use std::collections::HashMap;
    let count = parts.len();
    let mut volume: Vec<f64> = parts.iter().map(|p| p.volume).collect();
    let min = MIN_SHARE * volume.iter().sum::<f64>();
    let mut joined = Sets::new(count);
    let mut tiny: Vec<u32> = (0..count as u32)
        .filter(|&p| parts[p as usize].triangles > 0 && volume[p as usize] < min)
        .collect();
    if tiny.is_empty() {
        return joined;
    }
    tiny.sort_by(|&a, &b| volume[a as usize].total_cmp(&volume[b as usize]).then(a.cmp(&b)));

    let mut touching: Vec<HashMap<u32, usize>> = vec![HashMap::new(); count];
    for &[_, _, a, b] in &surface.seams {
        let (la, lb) = (labels[a as usize], labels[b as usize]);
        if la != lb && la != NONE && lb != NONE {
            *touching[la as usize].entry(lb).or_default() += 1;
            *touching[lb as usize].entry(la).or_default() += 1;
        }
    }
    // A sample of each part's surface, to find the nearest part to one that touches none.
    let mut samples: Vec<Vec<Vec3>> = vec![Vec::new(); count];
    let mut seen = vec![0usize; count];
    for (t, &l) in labels.iter().enumerate() {
        if l == NONE {
            continue;
        }
        let n = &mut seen[l as usize];
        *n += 1;
        let step = (parts[l as usize].triangles / 256).max(1);
        if (*n).is_multiple_of(step) {
            samples[l as usize].push(centre(&tris[t]));
        }
    }

    for p in tiny {
        if joined.find(p) != p || volume[p as usize] >= min {
            continue;
        }
        let mut contact: HashMap<u32, usize> = HashMap::new();
        for (&o, &n) in &touching[p as usize] {
            let o = joined.find(o);
            if o != p {
                *contact.entry(o).or_default() += n;
            }
        }
        let into = match contact
            .into_iter()
            .max_by_key(|&(o, n)| (n, std::cmp::Reverse(o)))
        {
            Some((o, _)) => o,
            None => {
                let mut best: Option<(f32, u32)> = None;
                for o in 0..count as u32 {
                    if joined.find(o) != o || o == p || samples[o as usize].is_empty() {
                        continue;
                    }
                    let d = samples[p as usize]
                        .iter()
                        .flat_map(|a| {
                            samples[o as usize]
                                .iter()
                                .map(move |b| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>())
                        })
                        .fold(f32::INFINITY, f32::min);
                    if best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, o));
                    }
                }
                match best {
                    Some((_, o)) => o,
                    None => continue,
                }
            }
        };
        let keep = joined.union(into, p);
        volume[keep as usize] += volume[p as usize];
        let moved = std::mem::take(&mut touching[p as usize]);
        for (o, n) in moved {
            *touching[keep as usize].entry(o).or_default() += n;
        }
        let moved = std::mem::take(&mut samples[p as usize]);
        samples[keep as usize].extend(moved);
    }
    joined
}

/// Union-find over grid points or parts.
struct Sets {
    parent: Vec<u32>,
}

impl Sets {
    fn new(n: usize) -> Sets {
        Sets {
            parent: (0..n as u32).collect(),
        }
    }

    /// A new set of its own.
    fn add(&mut self) -> u32 {
        let id = self.parent.len() as u32;
        self.parent.push(id);
        id
    }

    fn find(&mut self, mut a: u32) -> u32 {
        while self.parent[a as usize] != a {
            let up = self.parent[self.parent[a as usize] as usize];
            self.parent[a as usize] = up;
            a = up;
        }
        a
    }

    /// Joins two sets; returns the root kept.
    fn union(&mut self, a: u32, b: u32) -> u32 {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[b as usize] = a;
        }
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    fn cube(m: &mut Mesh, min: Vec3, max: Vec3) {
        let corner = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { max[a] } else { min[a] });
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        for [a, b, c, d] in faces {
            m.push(&[corner(a), corner(b), corner(c)]);
            m.push(&[corner(a), corner(c), corner(d)]);
        }
    }

    /// Two 20 mm boxes joined by a 4 mm bar: a dumbbell with a thin neck.
    fn dumbbell() -> Mesh {
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [20.0; 3]);
        cube(&mut m, [20.0, 8.0, 8.0], [40.0, 12.0, 12.0]);
        cube(&mut m, [40.0, 0.0, 0.0], [60.0, 20.0, 20.0]);
        m
    }

    #[test]
    fn a_thin_neck_splits_the_model() {
        let s = segment(&dumbbell(), 0.5, false, false);
        // The two heavy ends, and the bar between them.
        assert!(s.parts.len() >= 2, "{:?}", s.parts);
        assert!((s.parts[0].volume - 8000.0).abs() / 8000.0 < 0.2, "{:?}", s.parts);
        assert!((s.parts[1].volume - 8000.0).abs() / 8000.0 < 0.2, "{:?}", s.parts);
        assert_eq!(s.labels.len(), dumbbell().positions.len() / 9);
        // The first box's own faces all go to one part.
        let first = s.labels[0];
        assert!(s.labels[..12].iter().all(|&l| l == first));
        assert_ne!(first, s.labels[24]);
    }

    #[test]
    fn no_sensitivity_keeps_one_part() {
        let s = segment(&dumbbell(), 0.0, false, false);
        assert_eq!(s.parts.len(), 1, "{:?}", s.parts);
        assert!(s.labels.iter().all(|&l| l == 0));
    }

    #[test]
    fn a_box_is_one_part() {
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [20.0, 10.0, 30.0]);
        let s = segment(&m, 1.0, false, false);
        assert_eq!(s.parts.len(), 1, "{:?}", s.parts);
    }

    #[test]
    fn separate_shells_are_separate_parts() {
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [10.0; 3]);
        cube(&mut m, [30.0, 0.0, 0.0], [40.0, 10.0, 10.0]);
        let s = segment(&m, 0.0, false, false);
        assert_eq!(s.parts.len(), 2, "{:?}", s.parts);
        assert_eq!(s.parts[0].triangles + s.parts[1].triangles, 24);
    }

    #[test]
    fn smoothing_removes_specks_and_keeps_borders() {
        // A strip of 20 quads along x: the left half part 0, the right half part 1,
        // with one stray triangle of part 1 on the left.
        let mut tris: Vec<Triangle> = Vec::new();
        for i in 0..20 {
            let (x0, x1) = (i as f32, i as f32 + 1.0);
            tris.push([[x0, 0.0, 0.0], [x1, 0.0, 0.0], [x1, 1.0, 0.0]]);
            tris.push([[x0, 0.0, 0.0], [x1, 1.0, 0.0], [x0, 1.0, 0.0]]);
        }
        let mut labels: Vec<u32> = (0..40).map(|t| if t < 20 { 0 } else { 1 }).collect();
        labels[6] = 1;
        let smoothed = smooth(&Surface::weld(&tris), labels);
        assert_eq!(smoothed[6], 0);
        assert!(smoothed[..18].iter().all(|&l| l == 0), "{smoothed:?}");
        assert!(smoothed[22..].iter().all(|&l| l == 1), "{smoothed:?}");
    }

    /// A solid of revolution around z through the profile `(radius, z)`, from the
    /// bottom centre up to the top centre, closed with fans at both ends.
    fn revolve(profile: &[(f32, f32)], segments: usize) -> Mesh {
        let at = |r: f32, z: f32, k: usize| {
            let a = k as f32 / segments as f32 * std::f32::consts::TAU;
            [r * a.cos(), r * a.sin(), z]
        };
        // About 0.5 mm between rings, like the meshes of real models.
        let mut fine: Vec<(f32, f32)> = vec![profile[0]];
        for w in profile.windows(2) {
            let ((r0, z0), (r1, z1)) = (w[0], w[1]);
            let n = (((r1 - r0).powi(2) + (z1 - z0).powi(2)).sqrt() / 0.5)
                .ceil()
                .max(1.0) as usize;
            for i in 1..=n {
                let f = i as f32 / n as f32;
                fine.push((r0 + (r1 - r0) * f, z0 + (z1 - z0) * f));
            }
        }
        let mut m = Mesh::default();
        for w in fine.windows(2) {
            let ((r0, z0), (r1, z1)) = (w[0], w[1]);
            for k in 0..segments {
                let (a, b) = (at(r0, z0, k), at(r0, z0, k + 1));
                let (c, d) = (at(r1, z1, k + 1), at(r1, z1, k));
                if r0 > 0.0 {
                    m.push(&[a, b, c]);
                }
                if r1 > 0.0 {
                    m.push(&[a, c, d]);
                }
            }
        }
        m
    }

    /// A 20 mm disc with a 8 mm peg on top: a concave fold all around the peg's foot.
    fn peg() -> Mesh {
        revolve(
            &[
                (0.0, 0.0),
                (10.0, 0.0),
                (10.0, 6.0),
                (4.0, 6.0),
                (4.0, 18.0),
                (0.0, 18.0),
            ],
            96,
        )
    }

    #[test]
    fn a_fold_splits_the_surface() {
        let s = segment(&peg(), 0.5, true, false);
        assert_eq!(s.parts.len(), 2, "{:?}", s.parts);
        // The peg's top and the disc's bottom fall on either side of the fold.
        let m = peg();
        let tris = m.positions.as_chunks::<9>().0;
        let label = |z: f32| {
            let t = tris
                .iter()
                .position(|c| c[2] == z && c[5] == z && c[8] == z)
                .unwrap();
            s.labels[t]
        };
        assert_ne!(label(0.0), label(18.0));
    }

    #[test]
    fn a_fold_splits_the_surface_however_the_grid_falls() {
        // Stretched a little in height, the grid lies differently against the fold.
        for scale in [0.97f32, 0.98, 0.99, 1.01, 1.02, 1.03] {
            let mut m = peg();
            for z in m.positions.iter_mut().skip(2).step_by(3) {
                *z *= scale;
            }
            let s = segment(&m, 0.5, true, false);
            assert_eq!(s.parts.len(), 2, "scale {scale}: {:?}", s.parts);
        }
    }

    #[test]
    fn folds_ignore_convex_edges() {
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [20.0, 10.0, 30.0]);
        let s = segment(&m, 1.0, true, false);
        assert_eq!(s.parts.len(), 1, "{:?}", s.parts);
    }

    /// An open tube along z, `rings` rows of `segments` quads, as a surface to label.
    fn tube(segments: usize, rings: usize) -> Vec<Triangle> {
        let at = |k: usize, z: usize| {
            let a = k as f32 / segments as f32 * std::f32::consts::TAU;
            [10.0 * a.cos(), 10.0 * a.sin(), z as f32]
        };
        let mut tris = Vec::new();
        for z in 0..rings {
            for k in 0..segments {
                tris.push([at(k, z), at(k + 1, z), at(k + 1, z + 1)]);
                tris.push([at(k, z), at(k + 1, z + 1), at(k, z + 1)]);
            }
        }
        tris
    }

    #[test]
    fn clean_borders_merge_parts_touching_twice() {
        // Around the tube, part 1 is an arc between two stretches of part 0: they
        // meet at both ends of the arc, so they become one.
        let tris = tube(32, 4);
        let labels: Vec<u32> = (0..tris.len())
            .map(|t| u32::from((t / 2) % 32 >= 8 && (t / 2) % 32 < 16))
            .collect();
        let cleaned = clean_borders(&Surface::weld(&tris), labels);
        assert!(cleaned.iter().all(|&l| l == cleaned[0]), "{cleaned:?}");
    }

    #[test]
    fn clean_borders_keep_rings_and_drop_islands() {
        // Bottom half part 0, top half part 1: one border all around, kept. A speck
        // of part 1 down in part 0 is an island and goes back to part 0.
        let tris = tube(32, 8);
        let mut labels: Vec<u32> = (0..tris.len()).map(|t| u32::from(t >= tris.len() / 2)).collect();
        labels[10] = 1;
        let cleaned = clean_borders(&Surface::weld(&tris), labels);
        assert_eq!(cleaned[10], 0);
        assert!(cleaned[..tris.len() / 2].iter().all(|&l| l == 0));
        assert!(cleaned[tris.len() / 2..].iter().all(|&l| l == 1));
    }

    #[test]
    fn clean_borders_leave_lone_shells_alone() {
        // Two separate tubes, both labelled 0: the smaller one has nothing to cut
        // and stays in its part.
        let mut tris = tube(16, 4);
        let far: Vec<Triangle> = tube(16, 2)
            .into_iter()
            .map(|t| t.map(|v| [v[0] + 50.0, v[1], v[2]]))
            .collect();
        tris.extend(far);
        let labels = vec![0; tris.len()];
        let cleaned = clean_borders(&Surface::weld(&tris), labels);
        assert!(cleaned.iter().all(|&l| l == 0));
    }

    #[test]
    fn a_pinched_border_counts_twice() {
        // Two triangles' worth of edges meeting at corner 1: a figure eight.
        assert_eq!(curves(&[[0, 1], [1, 2], [2, 0], [1, 3], [3, 4], [4, 1]]), 2);
        assert_eq!(curves(&[[0, 1], [1, 2], [2, 3]]), 1);
    }

    #[test]
    fn specks_join_the_nearest_part() {
        // A big box and a tiny one apart from it: the speck joins the box.
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [20.0; 3]);
        cube(&mut m, [22.0, 0.0, 0.0], [22.6, 0.6, 0.6]);
        let s = segment(&m, 0.0, false, false);
        assert_eq!(s.parts.len(), 1, "{:?}", s.parts);
    }

    #[test]
    fn painted_volumes_split_the_inside() {
        // A 20 x 10 x 10 box with its left half painted 0 and right half 1, by the
        // centre of each face triangle: each half holds about half the volume.
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [20.0, 10.0, 10.0]);
        let labels: Vec<u16> = m
            .positions
            .as_chunks::<9>()
            .0
            .iter()
            .map(|c| u16::from((c[0] + c[3] + c[6]) / 3.0 > 10.0))
            .collect();
        let v = part_volumes(&m, &labels);
        assert_eq!(v.len(), 2);
        let total = v[0] + v[1];
        assert!((total - 2000.0).abs() / 2000.0 < 0.15, "{v:?}");
        assert!(v[0] > 0.2 * total && v[1] > 0.2 * total, "{v:?}");
    }

    #[test]
    fn distance_transform_of_a_line() {
        let f = [0.0, FAR, FAR, FAR, 0.0];
        let mut out = [0.0; 5];
        transform(&f, &mut out);
        assert_eq!(out, [0.0, 1.0, 4.0, 1.0, 0.0]);
    }
}
