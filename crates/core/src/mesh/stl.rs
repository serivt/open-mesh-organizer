//! STL parser, binary and ASCII.
//!
//! STL carries no units; by universal convention in 3D printing it is millimetres.

use super::{Mesh, MeshError, Triangle, TriangleSource};

const HEADER_LEN: usize = 80;
const PREAMBLE_LEN: usize = HEADER_LEN + 4;
const RECORD_LEN: usize = 50;

pub enum Stl<'a> {
    Binary(BinaryStl<'a>),
    Ascii(Mesh),
}

impl Stl<'_> {
    pub fn as_source(&self) -> &dyn TriangleSource {
        match self {
            Stl::Binary(b) => b,
            Stl::Ascii(m) => m,
        }
    }
}

/// Zero-copy view over the triangle records of a binary STL.
pub struct BinaryStl<'a> {
    records: &'a [u8],
}

impl TriangleSource for BinaryStl<'_> {
    fn triangle_count(&self) -> usize {
        self.records.len() / RECORD_LEN
    }

    fn for_each_triangle(&self, f: &mut dyn FnMut(&Triangle)) {
        for rec in self.records.as_chunks::<RECORD_LEN>().0 {
            // Skip the 12-byte facet normal: it is often wrong, and we recompute it.
            let v = |i: usize| {
                let o = 12 + i * 4;
                f32::from_le_bytes([rec[o], rec[o + 1], rec[o + 2], rec[o + 3]])
            };
            f(&[[v(0), v(1), v(2)], [v(3), v(4), v(5)], [v(6), v(7), v(8)]]);
        }
    }
}

pub fn parse(bytes: &[u8]) -> Result<Stl<'_>, MeshError> {
    if bytes.is_empty() {
        return Err(MeshError::Empty);
    }
    if let Some(count) = binary_triangle_count(bytes)
        && bytes.len() == PREAMBLE_LEN + count * RECORD_LEN
    {
        // Exact size match wins even when the header starts with "solid",
        // which many exporters write into binary files.
        return binary(bytes, count);
    }
    if looks_ascii(bytes) {
        return parse_ascii(bytes).map(Stl::Ascii);
    }
    match binary_triangle_count(bytes) {
        // Some exporters append padding after the last record.
        Some(count) if bytes.len() > PREAMBLE_LEN + count * RECORD_LEN => binary(bytes, count),
        Some(_) => Err(MeshError::Truncated),
        None => Err(MeshError::Truncated),
    }
}

fn binary_triangle_count(bytes: &[u8]) -> Option<usize> {
    let c = bytes.get(HEADER_LEN..PREAMBLE_LEN)?;
    Some(u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize)
}

fn binary(bytes: &[u8], count: usize) -> Result<Stl<'_>, MeshError> {
    if count == 0 {
        return Err(MeshError::Empty);
    }
    let end = PREAMBLE_LEN + count * RECORD_LEN;
    Ok(Stl::Binary(BinaryStl {
        records: &bytes[PREAMBLE_LEN..end],
    }))
}

fn looks_ascii(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    bytes[start..].starts_with(b"solid")
}

pub fn parse_ascii(bytes: &[u8]) -> Result<Mesh, MeshError> {
    let mut mesh = Mesh::default();
    let mut tri: Triangle = [[0.0; 3]; 3];
    let mut n = 0;
    let mut tokens = bytes.split(|b| b.is_ascii_whitespace()).filter(|t| !t.is_empty());

    while let Some(tok) = tokens.next() {
        if !tok.eq_ignore_ascii_case(b"vertex") {
            continue;
        }
        for coord in &mut tri[n] {
            let t = tokens.next().ok_or(MeshError::Truncated)?;
            *coord = std::str::from_utf8(t)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| {
                    MeshError::Malformed(format!("bad vertex coordinate {:?}", String::from_utf8_lossy(t)))
                })?;
        }
        n += 1;
        if n == 3 {
            mesh.push(&tri);
            n = 0;
        }
    }

    if n != 0 {
        return Err(MeshError::Truncated);
    }
    if mesh.positions.is_empty() {
        return Err(MeshError::Empty);
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Bounds;

    const TRI_A: Triangle = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 20.0, 0.0]];
    const TRI_B: Triangle = [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0], [0.0, 20.0, 30.0]];

    fn binary_stl(header: &[u8], tris: &[Triangle]) -> Vec<u8> {
        let mut out = vec![0u8; HEADER_LEN];
        out[..header.len()].copy_from_slice(header);
        out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for t in tris {
            out.extend_from_slice(&[0u8; 12]);
            for v in t {
                for c in v {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            out.extend_from_slice(&[0u8; 2]);
        }
        out
    }

    fn collect(src: &dyn TriangleSource) -> Vec<Triangle> {
        let mut v = Vec::new();
        src.for_each_triangle(&mut |t| v.push(*t));
        v
    }

    #[test]
    fn parses_binary() {
        let bytes = binary_stl(b"exported by test", &[TRI_A, TRI_B]);
        let stl = parse(&bytes).unwrap();
        assert!(matches!(stl, Stl::Binary(_)));
        assert_eq!(collect(stl.as_source()), vec![TRI_A, TRI_B]);
        assert_eq!(Bounds::of(stl.as_source()).size(), [10.0, 20.0, 30.0]);
    }

    #[test]
    fn binary_with_solid_header_is_detected_by_size() {
        let bytes = binary_stl(b"solid part exported by CAD", &[TRI_A]);
        let stl = parse(&bytes).unwrap();
        assert!(matches!(stl, Stl::Binary(_)));
        assert_eq!(collect(stl.as_source()), vec![TRI_A]);
    }

    #[test]
    fn binary_with_trailing_padding_is_accepted() {
        let mut bytes = binary_stl(b"", &[TRI_A]);
        bytes.extend_from_slice(&[0u8; 7]);
        assert_eq!(collect(parse(&bytes).unwrap().as_source()), vec![TRI_A]);
    }

    #[test]
    fn truncated_binary_is_an_error() {
        let bytes = binary_stl(b"", &[TRI_A, TRI_B]);
        let cut = &bytes[..bytes.len() - 10];
        assert!(matches!(parse(cut), Err(MeshError::Truncated)));
        assert!(matches!(parse(&bytes[..40]), Err(MeshError::Truncated)));
    }

    #[test]
    fn zero_triangle_binary_is_empty() {
        let bytes = binary_stl(b"", &[]);
        assert!(matches!(parse(&bytes), Err(MeshError::Empty)));
        assert!(matches!(parse(&[]), Err(MeshError::Empty)));
    }

    #[test]
    fn parses_ascii_with_crlf_and_odd_spacing() {
        let src = "  solid cube\r\n facet normal 0 0 1\r\n  outer loop\r\n\
                   vertex 0 0 0\r\n vertex 10 0 0\r\n\tvertex 0 20 0\r\n endloop\r\n endfacet\r\n\
                   FACET NORMAL 0 0 0 OUTER LOOP VERTEX 0 0 5 VERTEX 1e1 0 5 VERTEX 0 20 3.0E1 \
                   ENDLOOP ENDFACET\r\nendsolid cube\r\n";
        let stl = parse(src.as_bytes()).unwrap();
        assert!(matches!(stl, Stl::Ascii(_)));
        assert_eq!(collect(stl.as_source()), vec![TRI_A, TRI_B]);
    }

    #[test]
    fn truncated_ascii_is_an_error() {
        let src = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\n";
        assert!(matches!(parse(src.as_bytes()), Err(MeshError::Truncated)));
        let src = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0";
        assert!(matches!(parse(src.as_bytes()), Err(MeshError::Truncated)));
    }

    #[test]
    fn ascii_with_bad_number_is_malformed() {
        let src = "solid x\nvertex 0 0 zero\nvertex 1 0 0\nvertex 0 1 0\nendsolid";
        assert!(matches!(parse(src.as_bytes()), Err(MeshError::Malformed(_))));
    }

    #[test]
    fn ascii_without_facets_is_empty() {
        assert!(matches!(
            parse(b"solid empty\nendsolid empty\n"),
            Err(MeshError::Empty)
        ));
    }
}
