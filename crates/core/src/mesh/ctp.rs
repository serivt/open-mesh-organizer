//! ChiTuBox project files (`.ctp`): the models as placed on the plate, their supports
//! and a preview image of the plate. Print settings and slicing data are ignored.
//!
//! The format is undocumented. Layout as found in ChiTuBox files, all little-endian:
//!
//! | where             | field                                                    |
//! |-------------------|----------------------------------------------------------|
//! | file + 0x00       | magic `0xAB231253`                                       |
//! | file + 0x18       | `u64` offset of the first object                         |
//! | file + 0x50       | preview width, height (`u32` each)                       |
//! | file + 0x58       | preview offset, length (`u64` each), 16-bit RLE pixels   |
//! | object + 0x00     | magic `0xAB231254`                                       |
//! | object + 0x0C     | centre of the mesh's bounds, `[f32; 3]` (not needed)     |
//! | object + 0xC0     | `u64` offset of the object's mesh                        |
//! | object + 0xC8     | `u64` offset of the object's supports (end of the mesh)  |
//! | mesh + 0x00       | magic `0xAB231255`                                       |
//! | mesh + 0x08       | vertex offset, vertex count (`u64` each), `[f32; 3]` each |
//! | mesh + 0x18       | index offset, index count (`u64` each), `u32` each       |
//! | object + 0xD0     | `u64` number of support records                          |
//! | support + 0x00    | magic `0xAB231256`; records are 0x28 bytes apart         |
//! | support + 0x18    | segment count, segment offset (`u64` each)               |
//! | segment + 0x00    | kind (`u32`), sides (`u32`); segments are 0x30 bytes    |
//! | segment + 0x08    | ends `a`, `b` (`[f32; 3]` each), radii at `a`, `b` (`f32`) |
//!
//! Vertices are in millimetres, in the orientation the model was given in ChiTuBox
//! (often tilted for printing). Supports share their frame and reach down to the plate.
//! A segment is a tapered cylinder from `a` to `b`, except kind 9: a ball at the
//! midpoint (the knots where supports join).
//!
//! The header's object count is not known, so further objects are found by their magic
//! after the previous object's mesh, and only kept when every offset checks out.

use super::{Mesh, MeshError, Vec3};
use crate::render::Image;

const FILE_MAGIC: u32 = 0xAB23_1253;
const OBJECT_MAGIC: u32 = 0xAB23_1254;
const MESH_MAGIC: u32 = 0xAB23_1255;
const SUPPORT_MAGIC: u32 = 0xAB23_1256;
const BALL: u32 = 9;

/// Upper bound on objects; a plate never holds more and it bounds the scan.
const MAX_OBJECTS: usize = 256;
/// Previews are a few megapixels; anything larger is not a preview.
const MAX_PREVIEW_PIXELS: u64 = 16 * 1024 * 1024;
/// Bounds support records and segments per object; real plates have a few thousand.
const MAX_SUPPORTS: u64 = 1 << 20;
/// Sides of the cylinders built for supports.
const SIDES: usize = 8;

/// All objects on the plate as one triangle soup.
pub fn parse(bytes: &[u8]) -> Result<Mesh, MeshError> {
    let mut mesh = Mesh::default();
    for object in objects(bytes)? {
        read_mesh(bytes, &object, &mut mesh)?;
    }
    if mesh.positions.is_empty() {
        return Err(MeshError::Empty);
    }
    Ok(mesh)
}

/// The supports of every object, built as triangles in the models' frame. Empty when
/// there are none or they cannot be read: the model is still worth showing.
pub fn supports(bytes: &[u8]) -> Mesh {
    let mut mesh = Mesh::default();
    for object in objects(bytes).unwrap_or_default() {
        // Each object's supports are kept only when all of them read cleanly.
        let mut own = Mesh::default();
        if read_supports(bytes, object.offset, &mut own).is_some() {
            mesh.positions.extend_from_slice(&own.positions);
        }
    }
    mesh
}

/// The plate preview ChiTuBox stores, scaled to fit `size` × `size`. Its black
/// background becomes transparent, like rendered thumbnails.
pub fn preview(bytes: &[u8], size: u32) -> Option<Image> {
    if u32_at(bytes, 0) != Some(FILE_MAGIC) {
        return None;
    }
    let (width, height) = (u32_at(bytes, 0x50)?, u32_at(bytes, 0x54)?);
    let pixels = width as u64 * height as u64;
    if width == 0 || height == 0 || pixels > MAX_PREVIEW_PIXELS {
        return None;
    }
    let data = slice(bytes, u64_at(bytes, 0x58)?, u64_at(bytes, 0x60)?)?;
    let rgba = decode_rle(data, pixels as usize)?;
    Some(downscale(&rgba, width, height, size))
}

struct Object {
    offset: u64,
    vertex_offset: u64,
    vertex_count: u64,
    index_offset: u64,
    index_count: u64,
}

impl Object {
    /// Where the object's mesh data ends.
    fn end(&self) -> u64 {
        (self.vertex_offset + self.vertex_count * 12).max(self.index_offset + self.index_count * 4)
    }
}

/// Every object on the plate, with its mesh checked to lie within the file.
fn objects(bytes: &[u8]) -> Result<Vec<Object>, MeshError> {
    if u32_at(bytes, 0) != Some(FILE_MAGIC) {
        return Err(MeshError::Malformed("not a ChiTuBox project".into()));
    }
    let first = u64_at(bytes, 0x18).ok_or(MeshError::Truncated)?;
    let mut objects: Vec<Object> = Vec::new();
    let mut next = Some(first);
    while let Some(offset) = next.take() {
        let object = read_object(bytes, offset)?;
        next = find_object(bytes, object.end());
        objects.push(object);
        if objects.len() == MAX_OBJECTS {
            break;
        }
    }
    Ok(objects)
}

fn read_object(bytes: &[u8], offset: u64) -> Result<Object, MeshError> {
    let at = |rel: u64| offset.checked_add(rel).ok_or(MeshError::Truncated);
    if u32_at(bytes, at(0)?) != Some(OBJECT_MAGIC) {
        return Err(MeshError::Malformed("object record not found".into()));
    }
    let block = u64_at(bytes, at(0xC0)?).ok_or(MeshError::Truncated)?;

    if u32_at(bytes, block) != Some(MESH_MAGIC) {
        return Err(MeshError::Malformed("mesh block not found".into()));
    }
    let field = |rel: u64| {
        block
            .checked_add(rel)
            .and_then(|o| u64_at(bytes, o))
            .ok_or(MeshError::Truncated)
    };
    let object = Object {
        offset,
        vertex_offset: field(0x08)?,
        vertex_count: field(0x10)?,
        index_offset: field(0x18)?,
        index_count: field(0x20)?,
    };
    let within = |offset: u64, count: u64, size: u64| {
        count
            .checked_mul(size)
            .and_then(|len| slice(bytes, offset, len))
            .is_some()
    };
    if !within(object.vertex_offset, object.vertex_count, 12)
        || !within(object.index_offset, object.index_count, 4)
    {
        return Err(MeshError::Truncated);
    }
    if !object.index_count.is_multiple_of(3) {
        return Err(MeshError::Malformed("index count is not a multiple of 3".into()));
    }
    Ok(object)
}

/// Appends one object's triangles.
fn read_mesh(bytes: &[u8], object: &Object, mesh: &mut Mesh) -> Result<(), MeshError> {
    // Both ranges were checked by `read_object`.
    let vertices = slice(bytes, object.vertex_offset, object.vertex_count * 12).unwrap_or_default();
    let indices = slice(bytes, object.index_offset, object.index_count * 4).unwrap_or_default();
    let vertex = |i: u32| -> Result<[f32; 3], MeshError> {
        let o = (i as usize)
            .checked_mul(12)
            .filter(|o| o + 12 <= vertices.len())
            .ok_or_else(|| MeshError::Malformed(format!("index {i} is past the last vertex")))?;
        let c = |k: usize| f32::from_le_bytes(vertices[o + k..o + k + 4].try_into().unwrap());
        Ok([c(0), c(4), c(8)])
    };
    mesh.positions.reserve(object.index_count as usize * 3);
    for tri in indices.as_chunks::<12>().0 {
        let index = |k: usize| u32::from_le_bytes(tri[k..k + 4].try_into().unwrap());
        mesh.push(&[vertex(index(0))?, vertex(index(4))?, vertex(index(8))?]);
    }
    Ok(())
}

/// Appends the supports of the object at `offset`; `None` when anything is off.
fn read_supports(bytes: &[u8], offset: u64, mesh: &mut Mesh) -> Option<()> {
    let list = u64_at(bytes, offset.checked_add(0xC8)?)?;
    let count = u64_at(bytes, offset.checked_add(0xD0)?)?;
    if count > MAX_SUPPORTS {
        return None;
    }
    let mut segments_left = MAX_SUPPORTS;
    for k in 0..count {
        let record = list.checked_add(k * 0x28)?;
        if u32_at(bytes, record)? != SUPPORT_MAGIC {
            return None;
        }
        let segments = u64_at(bytes, record + 0x18)?;
        let first = u64_at(bytes, record + 0x20)?;
        segments_left = segments_left.checked_sub(segments)?;
        for s in 0..segments {
            let segment = slice(bytes, first.checked_add(s * 0x30)?, 0x30)?;
            let kind = u32::from_le_bytes(segment[..4].try_into().ok()?);
            let f = |i: usize| f32::from_le_bytes(segment[8 + i * 4..12 + i * 4].try_into().unwrap());
            let (a, b, ra, rb) = ([f(0), f(1), f(2)], [f(3), f(4), f(5)], f(6), f(7));
            let sane = |r: f32| r.is_finite() && (0.0..100.0).contains(&r);
            if !a.iter().chain(&b).all(|c| c.is_finite()) || !sane(ra) || !sane(rb) {
                return None;
            }
            if kind == BALL {
                ball(mesh, [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0), ra);
            } else {
                cylinder(mesh, a, b, ra, rb);
            }
        }
    }
    Some(())
}

/// A capped cylinder from `a` to `b`, tapering from radius `ra` to `rb`.
fn cylinder(mesh: &mut Mesh, a: Vec3, b: Vec3, ra: f32, rb: f32) {
    let axis = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let Some((u, v)) = perpendiculars(axis) else {
        return;
    };
    let ring = |center: Vec3, r: f32| -> [Vec3; SIDES] {
        std::array::from_fn(|i| {
            let t = i as f32 / SIDES as f32 * std::f32::consts::TAU;
            let (s, c) = t.sin_cos();
            [0, 1, 2].map(|k| center[k] + r * (c * u[k] + s * v[k]))
        })
    };
    let (ring_a, ring_b) = (ring(a, ra), ring(b, rb));
    for i in 0..SIDES {
        let j = (i + 1) % SIDES;
        mesh.push(&[ring_a[i], ring_a[j], ring_b[j]]);
        mesh.push(&[ring_a[i], ring_b[j], ring_b[i]]);
        mesh.push(&[a, ring_a[j], ring_a[i]]);
        mesh.push(&[b, ring_b[i], ring_b[j]]);
    }
}

/// A ball of radius `r`, in latitude bands.
fn ball(mesh: &mut Mesh, center: Vec3, r: f32) {
    const BANDS: usize = SIDES / 2;
    let point = |band: usize, side: usize| -> Vec3 {
        let polar = band as f32 / BANDS as f32 * std::f32::consts::PI;
        let azimuth = side as f32 / SIDES as f32 * std::f32::consts::TAU;
        let (ring, z) = (polar.sin() * r, polar.cos() * r);
        [
            center[0] + ring * azimuth.cos(),
            center[1] + ring * azimuth.sin(),
            center[2] + z,
        ]
    };
    for band in 0..BANDS {
        for side in 0..SIDES {
            let (p, q) = (point(band, side), point(band, side + 1));
            let (s, t) = (point(band + 1, side), point(band + 1, side + 1));
            if band > 0 {
                mesh.push(&[p, s, q]);
            }
            if band + 1 < BANDS {
                mesh.push(&[q, s, t]);
            }
        }
    }
}

/// Two unit vectors perpendicular to `axis` and to each other; `None` for a point.
fn perpendiculars(axis: Vec3) -> Option<(Vec3, Vec3)> {
    let length = axis.iter().map(|c| c * c).sum::<f32>().sqrt();
    if length < 1e-6 {
        return None;
    }
    let n = axis.map(|c| c / length);
    // Any vector not parallel to the axis gives the first perpendicular.
    let other = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let cross = |a: Vec3, b: Vec3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = cross(n, other);
    let ul = u.iter().map(|c| c * c).sum::<f32>().sqrt();
    let u = u.map(|c| c / ul);
    Some((u, cross(n, u)))
}

/// The next object record after `from`, if its mesh block is where it says.
fn find_object(bytes: &[u8], from: u64) -> Option<u64> {
    let start = usize::try_from(from).ok()?;
    let magic = OBJECT_MAGIC.to_le_bytes();
    let found = bytes.get(start..)?.windows(4).position(|w| w == magic)?;
    let offset = (start + found) as u64;
    let block = u64_at(bytes, offset + 0xC0)?;
    (block > offset && u32_at(bytes, block) == Some(MESH_MAGIC)).then_some(offset)
}

/// ChiTuBox preview RLE: 16-bit pixels, 5 bits per channel. Bit 5 marks a run whose
/// length minus one is in the low 12 bits of the next word.
fn decode_rle(data: &[u8], pixels: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(pixels * 4);
    let mut words = data.as_chunks::<2>().0.iter().map(|w| u16::from_le_bytes(*w));
    while let Some(color) = words.next() {
        let run = if color & 0x20 != 0 {
            1 + (words.next()? & 0x0FFF) as usize
        } else {
            1
        };
        let scale = |v: u16| ((v & 0x1F) << 3 | (v & 0x1F) >> 2) as u8;
        let rgb = [scale(color >> 11), scale(color >> 6), scale(color)];
        let alpha = if rgb == [0, 0, 0] { 0 } else { 255 };
        for _ in 0..run {
            out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
        }
        if out.len() > pixels * 4 {
            return None;
        }
    }
    (out.len() == pixels * 4).then_some(out)
}

/// Box filter into the largest size that fits `size` × `size`, keeping the aspect.
fn downscale(rgba: &[u8], width: u32, height: u32, size: u32) -> Image {
    let scale = (size as f32 / width.max(height) as f32).min(1.0);
    let (w, h) = (
        ((width as f32 * scale).round() as u32).max(1),
        ((height as f32 * scale).round() as u32).max(1),
    );
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let (y0, y1) = (y * height / h, ((y + 1) * height / h).max(y * height / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * width / w, ((x + 1) * width / w).max(x * width / w + 1));
            // Colors are averaged over opaque pixels only, so edges do not darken.
            let mut sum = [0u64; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = &rgba[((sy * width + sx) * 4) as usize..][..4];
                    let a = p[3] as u64;
                    for c in 0..3 {
                        sum[c] += p[c] as u64 * a;
                    }
                    sum[3] += a;
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as u64;
            let rgb = |c: usize| sum[c].checked_div(sum[3]).unwrap_or(0) as u8;
            pixels.extend_from_slice(&[rgb(0), rgb(1), rgb(2), (sum[3] / count) as u8]);
        }
    }
    Image {
        width: w,
        height: h,
        pixels,
    }
}

fn slice(bytes: &[u8], offset: u64, len: u64) -> Option<&[u8]> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::try_from(len).ok()?)?;
    bytes.get(start..end)
}

fn u32_at(bytes: &[u8], offset: u64) -> Option<u32> {
    Some(u32::from_le_bytes(slice(bytes, offset, 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], offset: u64) -> Option<u64> {
    Some(u64::from_le_bytes(slice(bytes, offset, 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::TriangleSource;

    fn put(buf: &mut Vec<u8>, offset: usize, data: &[u8]) {
        if buf.len() < offset + data.len() {
            buf.resize(offset + data.len(), 0);
        }
        buf[offset..offset + data.len()].copy_from_slice(data);
    }

    /// A project with a 2×1 preview and the given objects, each one triangle
    /// `(0,0,0) (1,0,0) (0,1,0)` moved by its offset.
    fn project(positions: &[[f32; 3]]) -> Vec<u8> {
        let mut f = Vec::new();
        put(&mut f, 0, &FILE_MAGIC.to_le_bytes());
        // Preview: a red pixel, then a run of one black pixel.
        let red: u16 = 0x1F << 11;
        let preview = [red.to_le_bytes(), 0x0020u16.to_le_bytes(), 0u16.to_le_bytes()].concat();
        put(&mut f, 0x50, &2u32.to_le_bytes());
        put(&mut f, 0x54, &1u32.to_le_bytes());
        put(&mut f, 0x58, &0x100u64.to_le_bytes());
        put(&mut f, 0x60, &(preview.len() as u64).to_le_bytes());
        put(&mut f, 0x100, &preview);

        let mut offset = 0x200;
        put(&mut f, 0x18, &(offset as u64).to_le_bytes());
        for pos in positions {
            let block = offset + 0x100;
            let (vertices, indices) = (block + 0x40, block + 0x40 + 36);
            put(&mut f, offset, &OBJECT_MAGIC.to_le_bytes());
            put(&mut f, offset + 0xC0, &(block as u64).to_le_bytes());
            put(&mut f, block, &MESH_MAGIC.to_le_bytes());
            for (rel, v) in [(0x08, vertices), (0x10, 3), (0x18, indices), (0x20, 3)] {
                put(&mut f, block + rel, &(v as u64).to_le_bytes());
            }
            let [x, y, z] = *pos;
            let coords: [f32; 9] = [x, y, z, x + 1., y, z, x, y + 1., z];
            put(
                &mut f,
                vertices,
                &coords.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>(),
            );
            put(
                &mut f,
                indices,
                &[0u32, 1, 2]
                    .iter()
                    .flat_map(|i| i.to_le_bytes())
                    .collect::<Vec<_>>(),
            );
            offset = indices + 12 + 0x20;
        }
        f
    }

    #[test]
    fn reads_every_object() {
        let mesh = parse(&project(&[[0., 0., 0.], [10., 20., 5.]])).unwrap();
        assert_eq!(mesh.triangle_count(), 2);
        assert_eq!(&mesh.positions[9..12], &[10., 20., 5.]);
        assert_eq!(&mesh.positions[12..15], &[11., 20., 5.]);
    }

    /// Adds one support record to the first object: a cylinder and a ball.
    fn with_supports(mut f: Vec<u8>) -> Vec<u8> {
        let (record, segments) = (f.len(), f.len() + 0x28);
        put(&mut f, 0x200 + 0xC8, &(record as u64).to_le_bytes());
        put(&mut f, 0x200 + 0xD0, &1u64.to_le_bytes());
        put(&mut f, record, &SUPPORT_MAGIC.to_le_bytes());
        put(&mut f, record + 0x18, &2u64.to_le_bytes());
        put(&mut f, record + 0x20, &(segments as u64).to_le_bytes());
        for (i, (kind, values)) in [
            (1u32, [0f32, 0., 5., 0., 0., -5., 0.5, 1.]),
            (BALL, [0., 0., 6., 0., 0., 7., 0.5, 0.5]),
        ]
        .into_iter()
        .enumerate()
        {
            let segment = segments + i * 0x30;
            put(&mut f, segment, &kind.to_le_bytes());
            put(&mut f, segment + 4, &7u32.to_le_bytes());
            let floats: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            put(&mut f, segment + 8, &floats);
            put(&mut f, segment + 0x2C, &[0; 4]);
        }
        f
    }

    #[test]
    fn builds_supports_in_the_model_frame() {
        let f = with_supports(project(&[[0.; 3]]));
        assert_eq!(
            parse(&f).unwrap().triangle_count(),
            1,
            "supports are not part of the model"
        );
        let built = supports(&f);
        assert_eq!(built.triangle_count(), 4 * SIDES + 2 * SIDES * (SIDES / 2 - 1));
        let bounds = crate::mesh::Bounds::of(&built);
        assert!((bounds.min[2] + 5.0).abs() < 1e-4 && (bounds.max[2] - 7.0).abs() < 1e-4);
        assert!((bounds.max[0] - 1.0).abs() < 1e-4, "widest end sets the radius");

        assert_eq!(supports(&project(&[[0.; 3]])).triangle_count(), 0);
        let mut broken = f.clone();
        let record = u64::from_le_bytes(broken[0x2C8..0x2D0].try_into().unwrap()) as usize;
        put(&mut broken, record, &0u32.to_le_bytes());
        assert_eq!(
            supports(&broken).triangle_count(),
            0,
            "unreadable supports are skipped"
        );
    }

    #[test]
    fn decodes_the_preview_with_a_transparent_background() {
        let image = preview(&project(&[[0.; 3]]), 256).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(image.pixel(1, 0)[3], 0);
    }

    #[test]
    fn rejects_broken_files() {
        assert!(parse(b"not a project").is_err());
        let mut f = project(&[[0.; 3]]);
        // Point an index past the last vertex.
        let block = 0x300;
        let indices = u64::from_le_bytes(f[block + 0x18..block + 0x20].try_into().unwrap()) as usize;
        put(&mut f, indices, &9u32.to_le_bytes());
        assert!(matches!(parse(&f), Err(MeshError::Malformed(_))));
        f.truncate(indices);
        assert!(matches!(parse(&f), Err(MeshError::Truncated)));
    }

    #[test]
    fn downscales_to_fit() {
        let rgba = vec![200u8; 400 * 100 * 4];
        let image = downscale(&rgba, 400, 100, 256);
        assert_eq!((image.width, image.height), (256, 64));
    }
}
