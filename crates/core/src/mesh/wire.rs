//! Binary mesh format sent to the viewer. Never JSON: a resin model can have
//! millions of triangles.
//!
//! Layout, all little-endian:
//!
//! | offset | type       | field                          |
//! |--------|------------|--------------------------------|
//! | 0      | `[u8; 4]`  | magic `OMOM`                   |
//! | 4      | `u32`      | triangle count                 |
//! | 8      | `[f32; 3]` | bounding box min (mm)          |
//! | 20     | `[f32; 3]` | bounding box max (mm)          |
//! | 32     | `[f32]`    | 9 floats (3 vertices) per tri  |
//!
//! Normals are not sent: the viewer shades flat from screen-space derivatives.
//!
//! A second block with the same layout may follow: the supports of a ChiTuBox
//! project. The first block's bounds are the model's alone.

use super::{Bounds, Format, MeshError, TriangleSource, blend, ctp, obj, stl, threemf};

pub const MAGIC: &[u8; 4] = b"OMOM";
pub const HEADER_LEN: usize = 32;

/// Parses a file and encodes it for the viewer.
pub fn load(format: Format, data: &[u8]) -> Result<Vec<u8>, MeshError> {
    match format {
        Format::Stl => Ok(encode(stl::parse(data)?.as_source())),
        Format::ThreeMf => Ok(encode(&threemf::parse(data)?.mesh)),
        Format::Obj => Ok(encode(&obj::parse(data)?)),
        Format::Blend => Ok(encode(&blend::parse(data)?)),
        Format::Ctp => {
            let mut out = encode(&ctp::parse(data)?);
            let supports = ctp::supports(data);
            if !supports.positions.is_empty() {
                out.extend(encode(&supports));
            }
            Ok(out)
        }
    }
}

/// Parses a file and hands its model's triangles to `f`, without the supports of
/// a ChiTuBox project.
pub fn with_model<R>(
    format: Format,
    data: &[u8],
    f: impl FnOnce(&dyn TriangleSource) -> R,
) -> Result<R, MeshError> {
    Ok(match format {
        Format::Stl => f(stl::parse(data)?.as_source()),
        Format::ThreeMf => f(&threemf::parse(data)?.mesh),
        Format::Obj => f(&obj::parse(data)?),
        Format::Blend => f(&blend::parse(data)?),
        Format::Ctp => f(&ctp::parse(data)?),
    })
}

pub fn encode(src: &dyn TriangleSource) -> Vec<u8> {
    let count = src.triangle_count();
    let bounds = Bounds::of(src);
    let (min, max) = if bounds.is_empty() {
        ([0.0; 3], [0.0; 3])
    } else {
        (bounds.min, bounds.max)
    };

    let mut out = Vec::with_capacity(HEADER_LEN + count * 36);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(count as u32).to_le_bytes());
    for c in min.iter().chain(&max) {
        out.extend_from_slice(&c.to_le_bytes());
    }
    src.for_each_triangle(&mut |tri| {
        for c in tri.iter().flatten() {
            out.extend_from_slice(&c.to_le_bytes());
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;

    fn f32_at(buf: &[u8], offset: usize) -> f32 {
        f32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn encodes_header_and_positions() {
        let mut m = Mesh::default();
        m.push(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 20.0, 5.0]]);
        m.push(&[[1.0, 1.0, -2.0], [2.0, 1.0, 0.0], [1.0, 2.0, 0.0]]);
        let buf = encode(&m);

        assert_eq!(&buf[..4], MAGIC);
        assert_eq!(u32::from_le_bytes(buf[4..8].try_into().unwrap()), 2);
        let header: Vec<f32> = (0..6).map(|i| f32_at(&buf, 8 + i * 4)).collect();
        assert_eq!(header, [0.0, 0.0, -2.0, 10.0, 20.0, 5.0]);
        assert_eq!(buf.len(), HEADER_LEN + 2 * 9 * 4);
        let positions: Vec<f32> = (0..18).map(|i| f32_at(&buf, HEADER_LEN + i * 4)).collect();
        assert_eq!(positions, m.positions);
    }

    #[test]
    fn header_keeps_positions_four_byte_aligned() {
        // Float32Array views require a 4-byte aligned offset.
        assert_eq!(HEADER_LEN % 4, 0);
    }

    #[test]
    fn empty_bounds_are_written_as_zero() {
        let mut m = Mesh::default();
        m.push(&[[f32::NAN; 3]; 3]);
        let buf = encode(&m);
        assert!((0..6).all(|i| f32_at(&buf, 8 + i * 4) == 0.0));
    }

    #[test]
    fn loads_both_formats() {
        let stl = b"solid t\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendsolid\n";
        let buf = load(Format::Stl, stl).unwrap();
        assert_eq!(buf.len(), HEADER_LEN + 36);
        assert!(load(Format::ThreeMf, b"not a zip").is_err());
    }
}
