//! 3MF parser: a zip (OPC package) holding one or more XML model parts.
//!
//! Supports the core spec plus the parts of the Production extension that slicers
//! such as Bambu Studio and OrcaSlicer rely on: components whose geometry lives in
//! a separate model part (`p:path`). Every build item is merged into one mesh.

use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, Cursor, Read};

use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use zip::ZipArchive;

use super::{Mesh, MeshError, Vec3};

const MODEL_REL: &str = "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel";
const THUMBNAIL_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail";
const DEFAULT_MODEL_PATH: &str = "3D/3dmodel.model";
/// Thumbnails some slicers write without declaring them in the relationships.
const FALLBACK_THUMBNAILS: &[&str] = &[
    "Metadata/plate_1.png",
    "Metadata/thumbnail.png",
    "Metadata/thumbnail.jpg",
];
const MAX_THUMBNAIL_BYTES: u64 = 8 * 1024 * 1024;
/// Guards against reference cycles between components.
const MAX_DEPTH: usize = 32;

pub struct ThreeMf {
    pub mesh: Mesh,
    /// Embedded PNG or JPEG preview, if the package carries a usable one.
    pub thumbnail: Option<Vec<u8>>,
}

pub fn parse(bytes: &[u8]) -> Result<ThreeMf, MeshError> {
    let mut pkg = Package::open(bytes)?;
    let rels = pkg.relationships("_rels/.rels")?;

    let root_path = rels
        .iter()
        .find(|(ty, _)| ty == MODEL_REL)
        .map(|(_, target)| normalize(target))
        .unwrap_or_else(|| DEFAULT_MODEL_PATH.to_string());

    let thumbnail = rels
        .iter()
        .filter(|(ty, _)| ty == THUMBNAIL_REL)
        .map(|(_, target)| normalize(target))
        .chain(FALLBACK_THUMBNAILS.iter().map(|s| s.to_string()))
        .find_map(|path| pkg.image(&path));

    // Load the root part and every part it references before emitting geometry.
    let mut parts: HashMap<String, ModelPart> = HashMap::new();
    let mut queue = VecDeque::from([root_path.clone()]);
    while let Some(path) = queue.pop_front() {
        if parts.contains_key(&path) {
            continue;
        }
        let part = pkg.model_part(&path)?;
        for r in part
            .objects
            .values()
            .flat_map(|o| &o.components)
            .chain(&part.build)
        {
            if let Some(p) = &r.path {
                queue.push_back(p.clone());
            }
        }
        parts.insert(path, part);
    }

    let root = &parts[&root_path];
    let scale = root.unit_scale;
    let mut mesh = Mesh::default();
    for item in &root.build {
        let path = item.path.as_deref().unwrap_or(&root_path);
        emit(&parts, path, item.object_id, &item.transform, scale, 0, &mut mesh)?;
    }

    if mesh.positions.is_empty() {
        return Err(MeshError::Empty);
    }
    Ok(ThreeMf { mesh, thumbnail })
}

fn emit(
    parts: &HashMap<String, ModelPart>,
    path: &str,
    object_id: u32,
    transform: &Transform,
    scale: f32,
    depth: usize,
    out: &mut Mesh,
) -> Result<(), MeshError> {
    if depth > MAX_DEPTH {
        return Err(MeshError::Malformed("component nesting too deep".into()));
    }
    let object = parts
        .get(path)
        .and_then(|p| p.objects.get(&object_id))
        .ok_or_else(|| MeshError::Malformed(format!("missing object {object_id} in {path}")))?;

    let vertex = |i: u32| {
        object
            .vertices
            .get(i as usize)
            .map(|v| transform.apply(v).map(|c| c * scale))
            .ok_or_else(|| MeshError::Malformed(format!("vertex index {i} out of range")))
    };
    for t in &object.triangles {
        out.push(&[vertex(t[0])?, vertex(t[1])?, vertex(t[2])?]);
    }

    for c in &object.components {
        let child_path = c.path.as_deref().unwrap_or(path);
        let child_transform = c.transform.then(transform);
        emit(
            parts,
            child_path,
            c.object_id,
            &child_transform,
            scale,
            depth + 1,
            out,
        )?;
    }
    Ok(())
}

/// 3MF affine transform: rows of a 4x3 matrix, applied to row vectors (`p * M`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Transform([f32; 12]);

impl Transform {
    const IDENTITY: Transform = Transform([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);

    fn parse(s: &str) -> Result<Transform, MeshError> {
        let mut m = [0.0f32; 12];
        let mut n = 0;
        for tok in s.split_ascii_whitespace() {
            if n == 12 {
                n += 1;
                break;
            }
            m[n] = tok
                .parse()
                .map_err(|_| MeshError::Malformed(format!("bad transform {s:?}")))?;
            n += 1;
        }
        if n != 12 {
            return Err(MeshError::Malformed(format!("bad transform {s:?}")));
        }
        Ok(Transform(m))
    }

    fn apply(&self, p: &Vec3) -> Vec3 {
        let m = &self.0;
        [
            p[0] * m[0] + p[1] * m[3] + p[2] * m[6] + m[9],
            p[0] * m[1] + p[1] * m[4] + p[2] * m[7] + m[10],
            p[0] * m[2] + p[1] * m[5] + p[2] * m[8] + m[11],
        ]
    }

    /// The transform that applies `self` first, then `next`.
    fn then(&self, next: &Transform) -> Transform {
        let (a, b) = (&self.0, &next.0);
        let mut c = [0.0f32; 12];
        for row in 0..4 {
            for col in 0..3 {
                let mut v = if row == 3 { b[9 + col] } else { 0.0 };
                for k in 0..3 {
                    v += a[row * 3 + k] * b[k * 3 + col];
                }
                c[row * 3 + col] = v;
            }
        }
        Transform(c)
    }
}

#[derive(Debug)]
struct ObjectRef {
    object_id: u32,
    /// Model part holding the object; `None` means the referencing part itself.
    path: Option<String>,
    transform: Transform,
}

#[derive(Default)]
struct Object {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    components: Vec<ObjectRef>,
}

struct ModelPart {
    unit_scale: f32,
    objects: HashMap<u32, Object>,
    build: Vec<ObjectRef>,
}

struct Package<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    /// Lower-cased entry name → entry index, for case-insensitive lookups.
    names: HashMap<Vec<u8>, usize>,
}

impl<'a> Package<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, MeshError> {
        let zip = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| MeshError::Malformed(format!("not a valid 3MF zip: {e}")))?;
        let names = zip
            .file_names_raw()
            .enumerate()
            .map(|(i, n)| (n.to_ascii_lowercase(), i))
            .collect();
        Ok(Package { zip, names })
    }

    fn entry(&mut self, path: &str) -> Option<zip::read::ZipFile<'_, Cursor<&'a [u8]>>> {
        let index = *self.names.get(path.to_ascii_lowercase().as_bytes())?;
        self.zip.by_index(index).ok()
    }

    /// `(type, target)` pairs of a relationships part; empty if it does not exist.
    fn relationships(&mut self, path: &str) -> Result<Vec<(String, String)>, MeshError> {
        let Some(entry) = self.entry(path) else {
            return Ok(Vec::new());
        };
        let mut reader = Reader::from_reader(BufReader::new(entry));
        let mut buf = Vec::new();
        let mut out = Vec::new();
        loop {
            match reader.read_event_into(&mut buf).map_err(xml_error)? {
                Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                    let (mut ty, mut target) = (None, None);
                    for (key, value) in attrs(&e)? {
                        match key.as_str() {
                            "Type" => ty = Some(value),
                            "Target" => target = Some(value),
                            _ => {}
                        }
                    }
                    if let (Some(ty), Some(target)) = (ty, target) {
                        out.push((ty, target));
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        Ok(out)
    }

    fn image(&mut self, path: &str) -> Option<Vec<u8>> {
        let entry = self.entry(path)?;
        if entry.size() > MAX_THUMBNAIL_BYTES {
            return None;
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.take(MAX_THUMBNAIL_BYTES).read_to_end(&mut data).ok()?;
        let is_png = data.starts_with(b"\x89PNG\r\n\x1a\n");
        let is_jpeg = data.starts_with(&[0xFF, 0xD8, 0xFF]);
        (is_png || is_jpeg).then_some(data)
    }

    fn model_part(&mut self, path: &str) -> Result<ModelPart, MeshError> {
        let entry = self
            .entry(path)
            .ok_or_else(|| MeshError::Malformed(format!("missing model part {path}")))?;
        parse_model(BufReader::new(entry))
    }
}

fn parse_model(input: impl std::io::BufRead) -> Result<ModelPart, MeshError> {
    let mut reader = Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut part = ModelPart {
        unit_scale: 1.0,
        objects: HashMap::new(),
        build: Vec::new(),
    };
    let mut current: Option<(u32, Object)> = None;

    loop {
        let event = reader.read_event_into(&mut buf).map_err(xml_error)?;
        match &event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "model" => {
                    let unit = attr(e, "unit")?.unwrap_or_default();
                    part.unit_scale = unit_scale(&unit)?;
                }
                "object" => {
                    let id = required_u32(e, "id")?;
                    let obj = Object::default();
                    if matches!(event, Event::Empty(_)) {
                        part.objects.insert(id, obj);
                    } else {
                        current = Some((id, obj));
                    }
                }
                "vertex" => {
                    if let Some((_, obj)) = current.as_mut() {
                        obj.vertices.push([
                            required_f32(e, "x")?,
                            required_f32(e, "y")?,
                            required_f32(e, "z")?,
                        ]);
                    }
                }
                "triangle" => {
                    if let Some((_, obj)) = current.as_mut() {
                        obj.triangles.push([
                            required_u32(e, "v1")?,
                            required_u32(e, "v2")?,
                            required_u32(e, "v3")?,
                        ]);
                    }
                }
                "component" => {
                    if let Some((_, obj)) = current.as_mut() {
                        obj.components.push(object_ref(e)?);
                    }
                }
                "item" => part.build.push(object_ref(e)?),
                _ => {}
            },
            Event::End(e) if e.local_name().as_ref() == "object" => {
                if let Some((id, obj)) = current.take() {
                    part.objects.insert(id, obj);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(part)
}

fn object_ref(e: &BytesStart) -> Result<ObjectRef, MeshError> {
    let transform = match attr(e, "transform")? {
        Some(s) => Transform::parse(&s)?,
        None => Transform::IDENTITY,
    };
    Ok(ObjectRef {
        object_id: required_u32(e, "objectid")?,
        path: attr(e, "path")?.map(|p| normalize(&p)),
        transform,
    })
}

fn unit_scale(unit: &str) -> Result<f32, MeshError> {
    Ok(match unit {
        "" | "millimeter" => 1.0,
        "micron" => 0.001,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        other => return Err(MeshError::Malformed(format!("unknown unit {other:?}"))),
    })
}

/// Package paths are absolute (`/3D/x.model`); zip entry names are not.
fn normalize(path: &str) -> String {
    path.trim_start_matches('/').to_string()
}

/// Attributes by local name, so `p:path` and `path` are the same key.
fn attrs(e: &BytesStart) -> Result<Vec<(String, String)>, MeshError> {
    e.attributes()
        .map(|a| {
            let a = a.map_err(|err| MeshError::Malformed(err.to_string()))?;
            Ok((a.key.local_name().as_ref().to_string(), a.value.into_owned()))
        })
        .collect()
}

fn attr(e: &BytesStart, name: &str) -> Result<Option<String>, MeshError> {
    Ok(attrs(e)?.into_iter().find(|(k, _)| k == name).map(|(_, v)| v))
}

fn required<T: std::str::FromStr>(e: &BytesStart, name: &str) -> Result<T, MeshError> {
    let key = name;
    let value = attr(e, name)?.ok_or_else(|| MeshError::Malformed(format!("missing attribute {key}")))?;
    value
        .trim()
        .parse()
        .map_err(|_| MeshError::Malformed(format!("bad value {value:?} for {key}")))
}

fn required_f32(e: &BytesStart, name: &str) -> Result<f32, MeshError> {
    required(e, name)
}

fn required_u32(e: &BytesStart, name: &str) -> Result<u32, MeshError> {
    required(e, name)
}

fn xml_error(e: quick_xml::Error) -> MeshError {
    MeshError::Malformed(format!("invalid XML: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Bounds, TriangleSource};
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
  <Relationship Target="/Metadata/thumbnail.png" Id="rel1" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"/>
</Relationships>"#;

    /// Unit square in XY plus a point at z = 1: two triangles, 1×1×1 bounds.
    const WEDGE: &str = r#"
      <mesh>
        <vertices>
          <vertex x="0" y="0" z="0"/>
          <vertex x="1" y="0" z="0"></vertex>
          <vertex x="1" y="1" z="0"/>
          <vertex x="0" y="1" z="1"/>
        </vertices>
        <triangles>
          <triangle v1="0" v2="1" v3="2"/>
          <triangle v1="0" v2="2" v3="3"/>
        </triangles>
      </mesh>"#;

    const PNG_STUB: &[u8] = b"\x89PNG\r\n\x1a\nnot-really-a-png";

    fn model(unit: &str, resources: &str, build: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="{unit}" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"
       xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
  <resources>{resources}</resources>
  <build>{build}</build>
</model>"#
        )
    }

    fn package(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn simple(unit: &str) -> Vec<u8> {
        let m = model(
            unit,
            &format!(r#"<object id="1" type="model">{WEDGE}</object>"#),
            r#"<item objectid="1"/>"#,
        );
        package(&[
            ("_rels/.rels", RELS.as_bytes()),
            ("3D/3dmodel.model", m.as_bytes()),
        ])
    }

    fn size(mesh: &Mesh) -> Vec3 {
        Bounds::of(mesh).size()
    }

    #[test]
    fn parses_simple_mesh() {
        let out = parse(&simple("millimeter")).unwrap();
        assert_eq!(out.mesh.triangle_count(), 2);
        assert_eq!(size(&out.mesh), [1.0, 1.0, 1.0]);
        assert!(out.thumbnail.is_none());
    }

    #[test]
    fn converts_units_to_millimetres() {
        assert_eq!(
            size(&parse(&simple("centimeter")).unwrap().mesh),
            [10.0, 10.0, 10.0]
        );
        assert_eq!(size(&parse(&simple("inch")).unwrap().mesh), [25.4, 25.4, 25.4]);
        assert!(matches!(parse(&simple("furlong")), Err(MeshError::Malformed(_))));
    }

    #[test]
    fn resolves_components_across_parts_with_transforms() {
        // Production-extension layout: geometry in a separate part, instanced twice.
        let part = model("millimeter", &format!(r#"<object id="7">{WEDGE}</object>"#), "");
        let root = model(
            "millimeter",
            r#"<object id="1">
                 <components>
                   <component p:path="/3D/Objects/part.model" objectid="7"/>
                   <component p:path="/3D/Objects/part.model" objectid="7"
                              transform="1 0 0 0 1 0 0 0 1 10 0 0"/>
                 </components>
               </object>"#,
            // Scale ×2 then lift by 5 mm: applied after the component transforms.
            r#"<item objectid="1" transform="2 0 0 0 2 0 0 0 2 0 0 5"/>"#,
        );
        let bytes = package(&[
            ("_rels/.rels", RELS.as_bytes()),
            ("3D/3dmodel.model", root.as_bytes()),
            ("3D/Objects/part.model", part.as_bytes()),
        ]);
        let out = parse(&bytes).unwrap();
        assert_eq!(out.mesh.triangle_count(), 4);
        let b = Bounds::of(&out.mesh);
        assert_eq!(b.min, [0.0, 0.0, 5.0]);
        assert_eq!(b.max, [22.0, 2.0, 7.0]);
    }

    #[test]
    fn transform_composition_order() {
        let rotate_z = Transform([0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        let translate_x = Transform([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 0.0, 0.0]);
        let p = [1.0, 0.0, 0.0];
        // Rotate (1,0,0) → (0,1,0), then translate → (5,1,0).
        assert_eq!(rotate_z.then(&translate_x).apply(&p), [5.0, 1.0, 0.0]);
        // Translate → (6,0,0), then rotate → (0,6,0).
        assert_eq!(translate_x.then(&rotate_z).apply(&p), [0.0, 6.0, 0.0]);
    }

    #[test]
    fn uses_thumbnail_declared_in_relationships() {
        let m = model(
            "millimeter",
            &format!(r#"<object id="1">{WEDGE}</object>"#),
            r#"<item objectid="1"/>"#,
        );
        let bytes = package(&[
            ("_rels/.rels", RELS.as_bytes()),
            ("3D/3dmodel.model", m.as_bytes()),
            ("Metadata/thumbnail.png", PNG_STUB),
        ]);
        assert_eq!(parse(&bytes).unwrap().thumbnail.as_deref(), Some(PNG_STUB));
    }

    #[test]
    fn falls_back_to_slicer_plate_thumbnail_without_rels() {
        let m = model(
            "millimeter",
            &format!(r#"<object id="1">{WEDGE}</object>"#),
            r#"<item objectid="1"/>"#,
        );
        let bytes = package(&[
            ("3D/3dmodel.model", m.as_bytes()),
            ("Metadata/plate_1.png", PNG_STUB),
        ]);
        assert_eq!(parse(&bytes).unwrap().thumbnail.as_deref(), Some(PNG_STUB));
    }

    #[test]
    fn ignores_thumbnail_that_is_not_an_image() {
        let m = model(
            "millimeter",
            &format!(r#"<object id="1">{WEDGE}</object>"#),
            r#"<item objectid="1"/>"#,
        );
        let bytes = package(&[
            ("_rels/.rels", RELS.as_bytes()),
            ("3D/3dmodel.model", m.as_bytes()),
            ("Metadata/thumbnail.png", b"garbage"),
        ]);
        assert!(parse(&bytes).unwrap().thumbnail.is_none());
    }

    #[test]
    fn rejects_broken_references() {
        let missing_object = model("millimeter", "", r#"<item objectid="3"/>"#);
        let bad_index = model(
            "millimeter",
            r#"<object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/></vertices>
               <triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>"#,
            r#"<item objectid="1"/>"#,
        );
        let missing_part = model(
            "millimeter",
            r#"<object id="1"><components><component p:path="/3D/nope.model" objectid="1"/></components></object>"#,
            r#"<item objectid="1"/>"#,
        );
        for m in [missing_object, bad_index, missing_part] {
            let bytes = package(&[("3D/3dmodel.model", m.as_bytes())]);
            assert!(matches!(parse(&bytes), Err(MeshError::Malformed(_))));
        }
    }

    #[test]
    fn rejects_component_cycles() {
        let m = model(
            "millimeter",
            r#"<object id="1"><components><component objectid="1"/></components></object>"#,
            r#"<item objectid="1"/>"#,
        );
        let bytes = package(&[("3D/3dmodel.model", m.as_bytes())]);
        assert!(matches!(parse(&bytes), Err(MeshError::Malformed(_))));
    }

    #[test]
    fn empty_build_is_empty() {
        let m = model("millimeter", &format!(r#"<object id="1">{WEDGE}</object>"#), "");
        let bytes = package(&[("3D/3dmodel.model", m.as_bytes())]);
        assert!(matches!(parse(&bytes), Err(MeshError::Empty)));
    }

    #[test]
    fn rejects_non_zip_and_bad_xml() {
        assert!(matches!(
            parse(b"definitely not a zip"),
            Err(MeshError::Malformed(_))
        ));
        let bytes = package(&[("3D/3dmodel.model", b"<model><resources><object id=\"1\">")]);
        // Unterminated XML yields no geometry rather than a panic.
        assert!(parse(&bytes).is_err());
        let bytes = package(&[("3D/3dmodel.model", b"<model><object id=\"x\"/></model>")]);
        assert!(matches!(parse(&bytes), Err(MeshError::Malformed(_))));
    }
}
