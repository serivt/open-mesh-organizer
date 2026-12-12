//! Mesh parsing. Every format is reduced to a stream of triangles in millimetres.

pub mod blend;
pub mod ctp;
pub mod obj;
pub mod stl;
pub mod threemf;
pub mod wire;

use std::fmt;
use std::path::Path;

pub type Vec3 = [f32; 3];
pub type Triangle = [Vec3; 3];

/// Anything that can hand out its triangles one by one.
///
/// Binary STL implements this directly over the file bytes so huge files can be
/// measured and rendered without materialising a second copy in memory.
pub trait TriangleSource {
    fn triangle_count(&self) -> usize;
    fn for_each_triangle(&self, f: &mut dyn FnMut(&Triangle));
}

/// Triangle soup: 9 floats (three xyz vertices) per triangle.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Mesh {
    pub positions: Vec<f32>,
}

impl Mesh {
    pub fn push(&mut self, tri: &Triangle) {
        for v in tri {
            self.positions.extend_from_slice(v);
        }
    }
}

impl TriangleSource for Mesh {
    fn triangle_count(&self) -> usize {
        self.positions.len() / 9
    }

    fn for_each_triangle(&self, f: &mut dyn FnMut(&Triangle)) {
        for c in self.positions.as_chunks::<9>().0 {
            f(&[[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]]);
        }
    }
}

/// Axis-aligned bounding box. Empty when `min > max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds {
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
    };

    pub fn of(src: &dyn TriangleSource) -> Bounds {
        let mut b = Bounds::EMPTY;
        src.for_each_triangle(&mut |tri| {
            for v in tri {
                b.include(v);
            }
        });
        b
    }

    pub fn include(&mut self, v: &Vec3) {
        // Non-finite vertices would poison the whole box.
        if !v.iter().all(|c| c.is_finite()) {
            return;
        }
        for (i, c) in v.iter().enumerate() {
            self.min[i] = self.min[i].min(*c);
            self.max[i] = self.max[i].max(*c);
        }
    }

    pub fn is_empty(&self) -> bool {
        (0..3).any(|i| self.min[i] > self.max[i])
    }

    pub fn size(&self) -> Vec3 {
        if self.is_empty() {
            return [0.0; 3];
        }
        [
            self.max[0] - self.min[0],
            self.max[1] - self.min[1],
            self.max[2] - self.min[2],
        ]
    }

    pub fn center(&self) -> Vec3 {
        [
            (self.min[0] + self.max[0]) * 0.5,
            (self.min[1] + self.max[1]) * 0.5,
            (self.min[2] + self.max[2]) * 0.5,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Stl = 1,
    ThreeMf = 2,
    Obj = 3,
    /// ChiTuBox project.
    Ctp = 4,
    Blend = 5,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Stl,
        Format::ThreeMf,
        Format::Obj,
        Format::Ctp,
        Format::Blend,
    ];

    pub fn from_path(path: &Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("stl") {
            Some(Format::Stl)
        } else if ext.eq_ignore_ascii_case("3mf") {
            Some(Format::ThreeMf)
        } else if ext.eq_ignore_ascii_case("obj") {
            Some(Format::Obj)
        } else if ext.eq_ignore_ascii_case("ctp") {
            Some(Format::Ctp)
        } else if ext.eq_ignore_ascii_case("blend") {
            Some(Format::Blend)
        } else {
            None
        }
    }

    pub fn from_i64(v: i64) -> Option<Format> {
        match v {
            1 => Some(Format::Stl),
            2 => Some(Format::ThreeMf),
            3 => Some(Format::Obj),
            4 => Some(Format::Ctp),
            5 => Some(Format::Blend),
            _ => None,
        }
    }

    /// Short lowercase name, as shown to users and used by the frontend.
    pub fn name(self) -> &'static str {
        match self {
            Format::Stl => "stl",
            Format::ThreeMf => "3mf",
            Format::Obj => "obj",
            Format::Ctp => "ctp",
            Format::Blend => "blend",
        }
    }

    pub fn from_name(name: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.name() == name)
    }
}

#[derive(Debug)]
pub enum MeshError {
    Empty,
    Truncated,
    Malformed(String),
    Io(std::io::Error),
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MeshError::Empty => write!(f, "file contains no geometry"),
            MeshError::Truncated => write!(f, "file is truncated"),
            MeshError::Malformed(msg) => write!(f, "malformed file: {msg}"),
            MeshError::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

impl std::error::Error for MeshError {}

impl From<std::io::Error> for MeshError {
    fn from(e: std::io::Error) -> Self {
        MeshError::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_ignore_non_finite_vertices() {
        let mut m = Mesh::default();
        m.push(&[[0.0, 0.0, 0.0], [2.0, 1.0, 0.0], [f32::NAN, 9.0, 9.0]]);
        let b = Bounds::of(&m);
        assert_eq!(b.min, [0.0, 0.0, 0.0]);
        assert_eq!(b.max, [2.0, 1.0, 0.0]);
        assert_eq!(b.size(), [2.0, 1.0, 0.0]);
    }

    #[test]
    fn empty_bounds_have_zero_size() {
        assert!(Bounds::EMPTY.is_empty());
        assert_eq!(Bounds::EMPTY.size(), [0.0; 3]);
    }

    #[test]
    fn format_from_extension_is_case_insensitive() {
        assert_eq!(Format::from_path(Path::new("a/b.STL")), Some(Format::Stl));
        assert_eq!(Format::from_path(Path::new("x.3Mf")), Some(Format::ThreeMf));
        assert_eq!(Format::from_path(Path::new("x.OBJ")), Some(Format::Obj));
        assert_eq!(Format::from_path(Path::new("Maria.ctp")), Some(Format::Ctp));
        assert_eq!(Format::from_path(Path::new("Bust.Blend")), Some(Format::Blend));
        assert_eq!(Format::from_path(Path::new("Bust.blend1")), None);
        assert_eq!(Format::from_path(Path::new("x.step")), None);
        assert_eq!(Format::from_path(Path::new("stl")), None);
    }
}
