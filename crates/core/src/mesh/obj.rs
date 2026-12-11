//! Wavefront OBJ: only vertex positions and faces are read. Texture coordinates,
//! normals, materials and groups do not matter for a thumbnail or a size.
//!
//! OBJ has no unit; like slicers, values are taken as millimetres. It is Y-up by
//! convention (Blender, ZBrush, Maya), so models are turned Z-up like STL and 3MF.

use super::{Mesh, MeshError};

pub fn parse(bytes: &[u8]) -> Result<Mesh, MeshError> {
    let mut vertices: Vec<[f32; 3]> = Vec::new();
    // Faces are resolved after reading every vertex: some exporters reference
    // vertices that are only defined further down.
    let mut corners: Vec<i64> = Vec::new();
    let mut face: Vec<i64> = Vec::with_capacity(8);

    for (n, line) in bytes.split(|b| *b == b'\n').enumerate() {
        let mut tokens = line.split(|b| b.is_ascii_whitespace()).filter(|t| !t.is_empty());
        match tokens.next() {
            Some(b"v") => {
                let mut v = [0.0f32; 3];
                for c in &mut v {
                    let t = tokens
                        .next()
                        .ok_or_else(|| malformed(n, "vertex with fewer than 3 coordinates"))?;
                    *c = number(t).ok_or_else(|| malformed(n, "bad vertex coordinate"))?;
                }
                let [x, y, z] = v;
                vertices.push([x, -z, y]);
            }
            Some(b"f") => {
                face.clear();
                for t in tokens {
                    // "v", "v/vt", "v//vn" or "v/vt/vn": only the position index matters.
                    let index = t.split(|b| *b == b'/').next().unwrap_or(t);
                    let index: i64 = number(index).ok_or_else(|| malformed(n, "bad face index"))?;
                    face.push(match index {
                        // Negative indices count back from the last vertex read so far.
                        ..0 => vertices.len() as i64 + index,
                        0 => return Err(malformed(n, "face index 0")),
                        _ => index - 1,
                    });
                }
                // Polygons are split into a fan around their first corner.
                for i in 1..face.len().saturating_sub(1) {
                    corners.extend([face[0], face[i], face[i + 1]]);
                }
            }
            _ => {}
        }
    }

    if corners.is_empty() {
        return Err(MeshError::Empty);
    }
    let mut mesh = Mesh {
        positions: Vec::with_capacity(corners.len() * 3),
    };
    for &i in &corners {
        let v = usize::try_from(i)
            .ok()
            .and_then(|i| vertices.get(i))
            .ok_or_else(|| MeshError::Malformed(format!("face refers to missing vertex {}", i + 1)))?;
        mesh.positions.extend_from_slice(v);
    }
    Ok(mesh)
}

fn number<T: std::str::FromStr>(token: &[u8]) -> Option<T> {
    std::str::from_utf8(token).ok()?.parse().ok()
}

fn malformed(line: usize, msg: &str) -> MeshError {
    MeshError::Malformed(format!("{msg} on line {}", line + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::TriangleSource;

    #[test]
    fn reads_triangles_and_fans_polygons() {
        let obj = b"# a quad and a triangle\r\n\
            o thing\n\
            v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n\
            vt 0 0\nvn 0 0 1\n\
            usemtl red\n\
            f 1/1/1 2/1/1 3/1/1 4/1/1\n\
            f 1//1 3//1 4//1\n";
        let mesh = parse(obj).unwrap();
        assert_eq!(mesh.triangle_count(), 3);
        // Y-up turned Z-up: (x, y, z) becomes (x, -z, y).
        assert_eq!(&mesh.positions[..9], &[0., 0., 0., 1., 0., 0., 1., 0., 1.]);
        assert_eq!(&mesh.positions[9..18], &[0., 0., 0., 1., 0., 1., 0., 0., 1.]);
    }

    #[test]
    fn negative_indices_count_back() {
        let mesh = parse(b"v 0 0 0\nv 2 0 0\nv 0 0 -3\nf -3 -2 -1\n").unwrap();
        assert_eq!(mesh.positions, [0., 0., 0., 2., 0., 0., 0., 3., 0.]);
    }

    #[test]
    fn faces_may_come_before_their_vertices() {
        let mesh = parse(b"f 1 2 3\nv 0 0 0\nv 1 0 0\nv 0 1 0\n").unwrap();
        assert_eq!(mesh.triangle_count(), 1);
    }

    #[test]
    fn rejects_broken_files() {
        assert!(matches!(parse(b""), Err(MeshError::Empty)));
        assert!(
            matches!(parse(b"v 0 0 0\nv 1 0 0\n"), Err(MeshError::Empty)),
            "points only"
        );
        assert!(matches!(
            parse(b"v 0 0 0\nf 1 2 3\n"),
            Err(MeshError::Malformed(_))
        ));
        assert!(matches!(parse(b"v 0 0\n"), Err(MeshError::Malformed(_))));
        assert!(matches!(parse(b"v 0 0 x\n"), Err(MeshError::Malformed(_))));
        assert!(matches!(
            parse(b"v 0 0 0\nf 0 1 1\n"),
            Err(MeshError::Malformed(_))
        ));
    }
}
