//! ChiTuBox project files (`.ctp`): the models as placed on the plate, plus a preview
//! image of the plate. Only the meshes and the preview are read; supports, print
//! settings and slicing data are ignored.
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
//!
//! Vertices are already in plate coordinates, in millimetres, in the orientation the
//! model was given in ChiTuBox (often tilted for printing).
//!
//! The header's object count is not known, so further objects are found by their magic
//! after the previous object's mesh, and only kept when every offset checks out.

use super::{Mesh, MeshError};
use crate::render::Image;

const FILE_MAGIC: u32 = 0xAB23_1253;
const OBJECT_MAGIC: u32 = 0xAB23_1254;
const MESH_MAGIC: u32 = 0xAB23_1255;

/// Upper bound on objects; a plate never holds more and it bounds the scan.
const MAX_OBJECTS: usize = 256;
/// Previews are a few megapixels; anything larger is not a preview.
const MAX_PREVIEW_PIXELS: u64 = 16 * 1024 * 1024;

/// All objects on the plate as one triangle soup.
pub fn parse(bytes: &[u8]) -> Result<Mesh, MeshError> {
    if u32_at(bytes, 0) != Some(FILE_MAGIC) {
        return Err(MeshError::Malformed("not a ChiTuBox project".into()));
    }
    let first = u64_at(bytes, 0x18).ok_or(MeshError::Truncated)?;
    let mut mesh = Mesh::default();
    let mut next = Some(first);
    let mut objects = 0;
    while let Some(offset) = next.take() {
        let end = read_object(bytes, offset, &mut mesh)?;
        objects += 1;
        if objects < MAX_OBJECTS {
            next = find_object(bytes, end);
        }
    }
    if mesh.positions.is_empty() {
        return Err(MeshError::Empty);
    }
    Ok(mesh)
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

/// Appends one object's triangles and returns where its mesh data ends.
fn read_object(bytes: &[u8], offset: u64, mesh: &mut Mesh) -> Result<u64, MeshError> {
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
    let (vertex_offset, vertex_count) = (field(0x08)?, field(0x10)?);
    let (index_offset, index_count) = (field(0x18)?, field(0x20)?);
    let vertices = slice(
        bytes,
        vertex_offset,
        vertex_count.checked_mul(12).ok_or(MeshError::Truncated)?,
    )
    .ok_or(MeshError::Truncated)?;
    let indices = slice(
        bytes,
        index_offset,
        index_count.checked_mul(4).ok_or(MeshError::Truncated)?,
    )
    .ok_or(MeshError::Truncated)?;
    if index_count % 3 != 0 {
        return Err(MeshError::Malformed("index count is not a multiple of 3".into()));
    }

    let vertex = |i: u32| -> Result<[f32; 3], MeshError> {
        let o = (i as usize)
            .checked_mul(12)
            .filter(|o| o + 12 <= vertices.len())
            .ok_or_else(|| MeshError::Malformed(format!("index {i} is past the last vertex")))?;
        let c = |k: usize| f32::from_le_bytes(vertices[o + k..o + k + 4].try_into().unwrap());
        Ok([c(0), c(4), c(8)])
    };
    mesh.positions.reserve(index_count as usize * 3);
    for tri in indices.as_chunks::<12>().0 {
        let index = |k: usize| u32::from_le_bytes(tri[k..k + 4].try_into().unwrap());
        mesh.push(&[vertex(index(0))?, vertex(index(4))?, vertex(index(8))?]);
    }
    Ok((vertex_offset + vertex_count * 12).max(index_offset + index_count * 4))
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
