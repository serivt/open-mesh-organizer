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

/// Splits `src` into parts. `sensitivity` runs from 0 (one part per shell) to 1
/// (a cut at nearly every change of thickness).
pub fn segment(src: &dyn TriangleSource, sensitivity: f32) -> Segments {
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
    let depth = thickness(&outside, &grid);
    let local = local_thickness(&depth, &outside, &grid);

    let (mut labels, count) = regions(&local, &outside, &grid, ratio);
    spread(&mut labels, &grid);

    let tri_labels: Vec<u32> = tris
        .par_iter()
        .map(|t| {
            let c = [0, 1, 2].map(|a| (t[0][a] + t[1][a] + t[2][a]) / 3.0);
            vote(c, &labels, &outside, &grid)
        })
        .collect();
    let tri_labels = smooth(&tris, tri_labels);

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

    // Small regions join the neighbour they touch most, smallest first, until none is left.
    let total: usize = size.iter().sum();
    let min = (MIN_SHARE * total as f64).ceil() as usize;
    let mut parts = Sets::new(count);
    loop {
        let mut order: Vec<u32> = (0..count as u32)
            .filter(|&p| parts.find(p) == p && size[p as usize] < min)
            .collect();
        order.sort_by_key(|&p| size[p as usize]);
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
            size[gone as usize] = 0;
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
fn smooth(tris: &[Triangle], mut labels: Vec<u32>) -> Vec<u32> {
    // Weld the corners that coincide, so triangles know their neighbours.
    let mut ids: std::collections::HashMap<[i64; 3], u32> = std::collections::HashMap::new();
    let corners: Vec<[u32; 3]> = tris
        .iter()
        .map(|t| {
            t.map(|v| {
                let key = v.map(|c| (c as f64 * 1e4).round() as i64);
                let next = ids.len() as u32;
                *ids.entry(key).or_insert(next)
            })
        })
        .collect();
    let mut around: Vec<Vec<u32>> = vec![Vec::new(); ids.len()];
    for (t, c) in corners.iter().enumerate() {
        for &v in c {
            around[v as usize].push(t as u32);
        }
    }

    for _ in 0..SPECK_ROUNDS {
        let next: Vec<u32> = (0..tris.len())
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
        let s = segment(&dumbbell(), 0.5);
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
        let s = segment(&dumbbell(), 0.0);
        assert_eq!(s.parts.len(), 1, "{:?}", s.parts);
        assert!(s.labels.iter().all(|&l| l == 0));
    }

    #[test]
    fn a_box_is_one_part() {
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [20.0, 10.0, 30.0]);
        let s = segment(&m, 1.0);
        assert_eq!(s.parts.len(), 1, "{:?}", s.parts);
    }

    #[test]
    fn separate_shells_are_separate_parts() {
        let mut m = Mesh::default();
        cube(&mut m, [0.0; 3], [10.0; 3]);
        cube(&mut m, [30.0, 0.0, 0.0], [40.0, 10.0, 10.0]);
        let s = segment(&m, 0.0);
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
        let smoothed = smooth(&tris, labels);
        assert_eq!(smoothed[6], 0);
        assert!(smoothed[..18].iter().all(|&l| l == 0), "{smoothed:?}");
        assert!(smoothed[22..].iter().all(|&l| l == 1), "{smoothed:?}");
    }

    #[test]
    fn distance_transform_of_a_line() {
        let f = [0.0, FAR, FAR, FAR, 0.0];
        let mut out = [0.0; 5];
        transform(&f, &mut out);
        assert_eq!(out, [0.0, 1.0, 4.0, 1.0, 0.0]);
    }
}
