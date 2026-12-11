//! CPU rasterizer for thumbnails: orthographic camera, z-buffer, flat shading.
//!
//! Deliberately independent of the webview and the GPU so thumbnails render the
//! same on every machine, in parallel, in the background.

use crate::mesh::{Bounds, Triangle, TriangleSource, Vec3};

/// Bumping this invalidates every cached rendered thumbnail.
pub const RENDERER_VERSION: u32 = 1;

const BASE_COLOR: Vec3 = [0.56, 0.63, 0.74];
const AMBIENT: f32 = 0.28;
/// Fraction of the image left empty around the model.
const MARGIN: f32 = 0.06;

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// RGBA8, straight (non-premultiplied) alpha.
    pub pixels: Vec<u8>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }
}

/// Renders a square `size`×`size` image, supersampled `ss`×`ss` per pixel.
/// The background is transparent so the UI theme shows through.
pub fn render(src: &dyn TriangleSource, bounds: &Bounds, size: u32, ss: u32) -> Image {
    let ss = ss.max(1);
    let big = size * ss;
    let camera = Camera::fit(bounds, big);
    let mut target = Target::new(big);
    src.for_each_triangle(&mut |tri| target.draw(&camera, tri));
    target.resolve(size, ss)
}

/// Orthographic camera looking at the model from front-right-above, Z up
/// (the usual orientation on a print bed).
struct Camera {
    right: Vec3,
    up: Vec3,
    /// Points from the model towards the camera.
    toward: Vec3,
    light: Vec3,
    center: Vec3,
    scale: f32,
    offset: [f32; 2],
    half: f32,
}

impl Camera {
    fn fit(bounds: &Bounds, size: u32) -> Camera {
        let toward = normalize([0.62, -1.0, 0.72]);
        let right = normalize(cross([0.0, 0.0, 1.0], toward));
        let up = cross(toward, right);
        let center = if bounds.is_empty() {
            [0.0; 3]
        } else {
            bounds.center()
        };

        // Fit the projected bounding box corners, not a bounding sphere, so
        // flat or elongated models fill the frame.
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        if !bounds.is_empty() {
            for i in 0..8 {
                let corner = [
                    if i & 1 == 0 { bounds.min[0] } else { bounds.max[0] },
                    if i & 2 == 0 { bounds.min[1] } else { bounds.max[1] },
                    if i & 4 == 0 { bounds.min[2] } else { bounds.max[2] },
                ];
                let d = sub(corner, center);
                let p = [dot(d, right), dot(d, up)];
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        let extent = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        let half = size as f32 * 0.5;
        let scale = if extent.is_finite() && extent > 0.0 {
            size as f32 * (1.0 - 2.0 * MARGIN) / extent
        } else {
            1.0
        };
        let offset = if extent.is_finite() {
            [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5]
        } else {
            [0.0; 2]
        };
        // Key light slightly left of and above the viewer.
        let light = normalize(add(add(toward, scale_vec(right, -0.45)), scale_vec(up, 0.55)));
        Camera {
            right,
            up,
            toward,
            light,
            center,
            scale,
            offset,
            half,
        }
    }

    /// Screen x, screen y (down), depth (larger is closer).
    fn project(&self, p: &Vec3) -> Vec3 {
        let d = sub(*p, self.center);
        [
            self.half + (dot(d, self.right) - self.offset[0]) * self.scale,
            self.half - (dot(d, self.up) - self.offset[1]) * self.scale,
            dot(d, self.toward),
        ]
    }
}

struct Target {
    size: u32,
    depth: Vec<f32>,
    shade: Vec<f32>,
}

impl Target {
    fn new(size: u32) -> Target {
        let n = (size * size) as usize;
        Target {
            size,
            depth: vec![f32::NEG_INFINITY; n],
            shade: vec![-1.0; n],
        }
    }

    fn draw(&mut self, cam: &Camera, tri: &Triangle) {
        if !tri.iter().flatten().all(|c| c.is_finite()) {
            return;
        }
        let n = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]));
        let len = dot(n, n).sqrt();
        if len == 0.0 || !len.is_finite() {
            return;
        }
        // Two-sided lighting: STL winding is often inconsistent.
        let mut n = scale_vec(n, 1.0 / len);
        if dot(n, cam.toward) < 0.0 {
            n = scale_vec(n, -1.0);
        }
        let shade = AMBIENT + (1.0 - AMBIENT) * dot(n, cam.light).max(0.0);

        let [a, b, c] = tri.map(|v| cam.project(&v));
        let area = edge(a, b, c);
        if area == 0.0 {
            return;
        }
        let max = self.size as f32 - 1.0;
        let x0 = a[0].min(b[0]).min(c[0]).floor().max(0.0);
        let x1 = a[0].max(b[0]).max(c[0]).ceil().min(max);
        let y0 = a[1].min(b[1]).min(c[1]).floor().max(0.0);
        let y1 = a[1].max(b[1]).max(c[1]).ceil().min(max);
        if x0 > x1 || y0 > y1 {
            return;
        }

        let inv = 1.0 / area;
        for y in y0 as u32..=y1 as u32 {
            for x in x0 as u32..=x1 as u32 {
                let p = [x as f32 + 0.5, y as f32 + 0.5, 0.0];
                // Barycentric weights; all share the sign of `area` when inside.
                let w0 = edge(b, c, p) * inv;
                let w1 = edge(c, a, p) * inv;
                let w2 = edge(a, b, p) * inv;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let i = (y * self.size + x) as usize;
                if z > self.depth[i] {
                    self.depth[i] = z;
                    self.shade[i] = shade;
                }
            }
        }
    }

    /// Box-filters the supersampled buffer down to the output size.
    fn resolve(&self, size: u32, ss: u32) -> Image {
        let mut pixels = Vec::with_capacity((size * size * 4) as usize);
        let samples = (ss * ss) as f32;
        for y in 0..size {
            for x in 0..size {
                let (mut covered, mut sum) = (0u32, 0.0f32);
                for sy in 0..ss {
                    for sx in 0..ss {
                        let i = ((y * ss + sy) * self.size + x * ss + sx) as usize;
                        if self.shade[i] >= 0.0 {
                            covered += 1;
                            sum += self.shade[i];
                        }
                    }
                }
                if covered == 0 {
                    pixels.extend_from_slice(&[0, 0, 0, 0]);
                    continue;
                }
                let s = sum / covered as f32;
                let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                pixels.extend_from_slice(&[
                    to_u8(BASE_COLOR[0] * s),
                    to_u8(BASE_COLOR[1] * s),
                    to_u8(BASE_COLOR[2] * s),
                    to_u8(covered as f32 / samples),
                ]);
            }
        }
        Image {
            width: size,
            height: size,
            pixels,
        }
    }
}

fn edge(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale_vec(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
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

fn normalize(a: Vec3) -> Vec3 {
    scale_vec(a, 1.0 / dot(a, a).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    /// Axis-aligned box as 12 triangles.
    fn cube(min: Vec3, max: Vec3) -> Mesh {
        let v = |i: usize| {
            [
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            ]
        };
        let quads = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        let mut m = Mesh::default();
        for q in quads {
            m.push(&[v(q[0]), v(q[1]), v(q[2])]);
            m.push(&[v(q[0]), v(q[2]), v(q[3])]);
        }
        m
    }

    fn draw(mesh: &Mesh, size: u32, ss: u32) -> Image {
        render(mesh, &Bounds::of(mesh), size, ss)
    }

    fn alpha(img: &Image, x: u32, y: u32) -> u8 {
        img.pixel(x, y)[3]
    }

    #[test]
    fn cube_covers_center_and_leaves_corners_empty() {
        let img = draw(&cube([0.0; 3], [10.0; 3]), 64, 1);
        assert_eq!((img.width, img.height, img.pixels.len()), (64, 64, 64 * 64 * 4));
        assert_eq!(alpha(&img, 32, 32), 255);
        for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63)] {
            assert_eq!(alpha(&img, x, y), 0, "corner {x},{y} should be transparent");
        }
    }

    #[test]
    fn model_is_fitted_regardless_of_scale_and_position() {
        let small = draw(&cube([0.0; 3], [0.01; 3]), 48, 1);
        let huge = draw(&cube([5000.0; 3], [9000.0; 3]), 48, 1);
        assert_eq!(small, huge);
    }

    #[test]
    fn margin_is_respected() {
        let img = draw(&cube([0.0; 3], [10.0, 40.0, 5.0]), 100, 1);
        let margin = (100.0 * MARGIN) as u32 - 1;
        for i in 0..100 {
            for (x, y) in [(i, 0), (i, 99), (0, i), (99, i)] {
                assert_eq!(alpha(&img, x, y), 0);
            }
            for k in 0..margin {
                assert_eq!(alpha(&img, k, i), 0);
            }
        }
    }

    #[test]
    fn z_buffer_keeps_the_nearest_surface() {
        // A box far from the camera and a tilted triangle in front of it, whose
        // shade differs from every box face.
        let back = cube([0.0, 10.0, 0.0], [10.0, 11.0, 10.0]);
        let mut front = Mesh::default();
        front.push(&[[3.0, 0.0, 3.0], [7.0, 0.0, 3.0], [5.0, -2.0, 7.0]]);

        let mut all = back.clone();
        all.positions.extend(&front.positions);
        let bounds = Bounds::of(&all);
        let front_only = render(&front, &bounds, 64, 1);
        let back_only = render(&back, &bounds, 64, 1);

        for (a, b) in [(&back, &front), (&front, &back)] {
            let mut scene = a.clone();
            scene.positions.extend(&b.positions);
            let img = render(&scene, &bounds, 64, 1);
            let mut checked = 0;
            for y in 0..64 {
                for x in 0..64 {
                    if front_only.pixel(x, y)[3] == 255 {
                        assert_eq!(img.pixel(x, y), front_only.pixel(x, y));
                        assert_ne!(img.pixel(x, y), back_only.pixel(x, y));
                        checked += 1;
                    }
                }
            }
            assert!(checked > 20);
        }
    }

    #[test]
    fn faces_get_distinct_flat_shades() {
        let img = draw(&cube([0.0; 3], [10.0; 3]), 128, 1);
        let mut shades: Vec<[u8; 4]> = img
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] == 255)
            .copied()
            .collect();
        shades.sort();
        shades.dedup();
        // Three visible faces, three distinct flat colors.
        assert_eq!(shades.len(), 3, "{shades:?}");
    }

    #[test]
    fn supersampling_softens_edges() {
        let mesh = cube([0.0; 3], [10.0; 3]);
        let hard = draw(&mesh, 64, 1);
        let soft = draw(&mesh, 64, 3);
        let partial = |img: &Image| {
            img.pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 0 && p[3] < 255)
                .count()
        };
        assert_eq!(partial(&hard), 0);
        assert!(partial(&soft) > 0);
    }

    #[test]
    fn degenerate_and_non_finite_triangles_are_skipped() {
        let mut m = Mesh::default();
        m.push(&[[0.0; 3], [0.0; 3], [0.0; 3]]);
        m.push(&[[0.0; 3], [1.0, 1.0, 1.0], [2.0, 2.0, 2.0]]);
        m.push(&[[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        m.push(&[[f32::INFINITY, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        let img = draw(&m, 32, 2);
        assert!(img.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
    }

    #[test]
    fn empty_mesh_renders_transparent_image() {
        let img = render(&Mesh::default(), &Bounds::EMPTY, 16, 2);
        assert_eq!(img.pixels, vec![0; 16 * 16 * 4]);
    }

    #[test]
    fn rendering_is_deterministic() {
        let mesh = cube([0.0; 3], [3.0, 7.0, 2.0]);
        assert_eq!(draw(&mesh, 40, 2), draw(&mesh, 40, 2));
    }
}
