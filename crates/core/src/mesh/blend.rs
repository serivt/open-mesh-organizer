//! Blender `.blend` files: every mesh object, placed where its transform puts it.
//!
//! A .blend file is a dump of Blender's memory: a header, then blocks of structs, each
//! tagged with the address it had when saved and its struct type, plus a catalogue
//! (`DNA1`) describing the fields of every struct. Reading fields by name through that
//! catalogue is what lets one reader handle files from 2.7x to 5.x.
//!
//! Files may be compressed with gzip (before 3.0) or zstd (3.0 onward). Blender 5.0
//! introduced a longer header and 64-bit block sizes.
//!
//! Where a mesh keeps its geometry changed over the years; the newest place is tried
//! first:
//! - positions: the `position` attribute (attribute storage from 4.5, a custom data
//!   layer from 3.5), else `MVert.co`;
//! - faces: an offsets array plus the `.corner_vert` attribute (3.6 onward), else
//!   `MPoly` + `MLoop` (2.63 onward). Files older than 2.63 are not read.
//!
//! Every mesh object is placed by its location, rotation, scale and parents (newer
//! files no longer store the final matrix). Objects Blender does not draw as solids
//! (disabled, or shown as bounds or wire, like boolean cutters) are left out unless
//! nothing else has geometry. Modifiers (mirror, subdivision, armature...),
//! constraints and instanced collections are not applied, so rigged models show
//! their rest pose; curves, text and metaballs are ignored. Like Blender's STL
//! exporter by default, one Blender unit is taken as one millimetre.

use std::collections::HashMap;
use std::io::Read;

use super::{Mesh, MeshError, Vec3};

/// Decompressed files larger than this are refused rather than exhausting memory.
const MAX_BYTES: usize = 4 << 30;

/// One block of the file: structs of type `sdna`, or raw data.
#[derive(Debug, Clone)]
struct Block {
    code: [u8; 4],
    sdna: usize,
    /// The data-block (object, mesh...) a `DATA` block belongs to; any other block
    /// is its own.
    scope: usize,
    start: usize,
    len: usize,
}

/// A pointer read from a struct. Data-blocks have unique addresses, but the
/// addresses of their `DATA` blocks are only unique within each data-block (Blender
/// 5 writes the same ones again for each), so a pointer is resolved in the scope of
/// the struct it was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ptr {
    scope: usize,
    addr: u64,
}

impl Ptr {
    fn is_null(self) -> bool {
        self.addr == 0
    }
}

#[derive(Debug, Clone)]
struct Field {
    /// Name without pointer stars or array sizes, e.g. `co` for `co[3]`.
    name: String,
    kind: usize,
    offset: usize,
    size: usize,
    pointer: bool,
}

#[derive(Debug, Clone)]
struct Struct {
    kind: usize,
    size: usize,
    fields: Vec<Field>,
}

/// The struct catalogue stored in the `DNA1` block.
#[derive(Debug, Default)]
struct Dna {
    types: Vec<String>,
    sizes: Vec<usize>,
    structs: Vec<Struct>,
    /// Struct index by type name.
    by_name: HashMap<String, usize>,
}

struct File {
    data: Vec<u8>,
    pointer: usize,
    big_endian: bool,
    blocks: Vec<Block>,
    /// Data-blocks by address.
    ids: HashMap<u64, usize>,
    /// `DATA` blocks by scope and address.
    data_blocks: HashMap<(usize, u64), usize>,
    dna: Dna,
}

fn malformed(msg: impl Into<String>) -> MeshError {
    MeshError::Malformed(msg.into())
}

/// The file's bytes, decompressed if needed.
fn decompress(bytes: &[u8]) -> Result<Vec<u8>, MeshError> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::MultiGzDecoder::new(bytes)
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|e| malformed(format!("bad gzip data: {e}")))?;
        check_size(out)
    } else if bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        unzstd(bytes)
    } else {
        Ok(bytes.to_vec())
    }
}

fn check_size(out: Vec<u8>) -> Result<Vec<u8>, MeshError> {
    if out.len() > MAX_BYTES {
        return Err(malformed("the file is too large once decompressed"));
    }
    Ok(out)
}

/// Every zstd frame in turn. Blender writes several, plus a skippable seek table.
fn unzstd(mut input: &[u8]) -> Result<Vec<u8>, MeshError> {
    use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
    use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};

    let bad = |e: &dyn std::fmt::Display| malformed(format!("bad zstd data: {e}"));
    let mut decoder = FrameDecoder::new();
    let mut out = Vec::new();
    while !input.is_empty() {
        match decoder.init(&mut input) {
            Ok(()) => {}
            Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                length, ..
            })) => {
                input = input
                    .get(length as usize..)
                    .ok_or_else(|| malformed("truncated zstd frame"))?;
                continue;
            }
            Err(e) => return Err(bad(&e)),
        }
        while !decoder.is_finished() {
            decoder
                .decode_blocks(&mut input, BlockDecodingStrategy::UptoBytes(1 << 20))
                .map_err(|e| bad(&e))?;
            decoder.read_to_end(&mut out).map_err(|e| bad(&e))?;
            if out.len() > MAX_BYTES {
                return check_size(out);
            }
        }
        decoder.read_to_end(&mut out).map_err(|e| bad(&e))?;
    }
    check_size(out)
}

impl File {
    fn parse(bytes: &[u8]) -> Result<File, MeshError> {
        let data = decompress(bytes)?;
        if !data.starts_with(b"BLENDER") {
            return Err(malformed("not a Blender file"));
        }
        // "BLENDER-v405": pointer size ('_' 4, '-' 8), endianness ('v' little), version.
        // "BLENDER17-01v0500": header size, file format version, endianness, version.
        let (header, pointer, big_endian, large) = match &data[7..] {
            [b'1', b'7', b'-', b'0', b'1', e, ..] => (17, 8, *e == b'V', true),
            [p @ (b'_' | b'-'), e @ (b'v' | b'V'), ..] => {
                (12, if *p == b'_' { 4 } else { 8 }, *e == b'V', false)
            }
            _ => return Err(malformed("unsupported Blender file header")),
        };
        let mut file = File {
            data,
            pointer,
            big_endian,
            blocks: Vec::new(),
            ids: HashMap::new(),
            data_blocks: HashMap::new(),
            dna: Dna::default(),
        };
        let mut at = header;
        let mut scope = usize::MAX;
        loop {
            let head = if large { 32 } else { 16 + pointer };
            if file.data.len() < at + head {
                return Err(MeshError::Truncated);
            }
            let code: [u8; 4] = file.data[at..at + 4].try_into().unwrap();
            // The address the data had in memory when saved; pointers refer to it.
            let (len, addr, sdna) = if large {
                (file.u64(at + 16), file.u64(at + 8), file.u32(at + 4))
            } else {
                (
                    file.u32(at + 4) as u64,
                    file.ptr(at + 8),
                    file.u32(at + 8 + pointer),
                )
            };
            if &code == b"ENDB" {
                break;
            }
            let start = at + head;
            let len = usize::try_from(len).map_err(|_| MeshError::Truncated)?;
            let end = start.checked_add(len).ok_or(MeshError::Truncated)?;
            if end > file.data.len() {
                return Err(MeshError::Truncated);
            }
            let index = file.blocks.len();
            if &code == b"DATA" {
                file.data_blocks.entry((scope, addr)).or_insert(index);
            } else {
                scope = index;
                file.ids.entry(addr).or_insert(index);
            }
            file.blocks.push(Block {
                code,
                sdna: sdna as usize,
                scope,
                start,
                len,
            });
            at = end;
        }
        let dna = file
            .blocks
            .iter()
            .find(|b| &b.code == b"DNA1")
            .ok_or_else(|| malformed("no struct catalogue (DNA1)"))?;
        file.dna = file.read_dna(dna.start, dna.start + dna.len)?;
        Ok(file)
    }

    fn bytes<const N: usize>(&self, at: usize) -> [u8; N] {
        let mut b: [u8; N] = self
            .data
            .get(at..at + N)
            .and_then(|s| s.try_into().ok())
            .unwrap_or([0; N]);
        if self.big_endian {
            b.reverse();
        }
        b
    }

    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.bytes(at))
    }

    fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.bytes(at))
    }

    fn u64(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.bytes(at))
    }

    fn f32(&self, at: usize) -> f32 {
        f32::from_le_bytes(self.bytes(at))
    }

    fn ptr(&self, at: usize) -> u64 {
        if self.pointer == 4 {
            self.u32(at) as u64
        } else {
            self.u64(at)
        }
    }

    /// Parses `SDNA`: names, types, type sizes and struct layouts, each list
    /// 4-byte aligned.
    fn read_dna(&self, start: usize, end: usize) -> Result<Dna, MeshError> {
        let bad = || malformed("bad struct catalogue (DNA1)");
        let mut at = start;
        let tag = |at: &mut usize, name: &[u8]| -> Result<(), MeshError> {
            // Aligned within the block; the block itself may start anywhere.
            *at = start + ((*at - start + 3) & !3);
            if self.data.get(*at..*at + 4) != Some(name) {
                return Err(bad());
            }
            *at += 4;
            Ok(())
        };
        let strings = |at: &mut usize| -> Result<Vec<String>, MeshError> {
            let n = self.u32(*at) as usize;
            *at += 4;
            let mut out = Vec::with_capacity(n.min(1 << 16));
            for _ in 0..n {
                let rest = self.data.get(*at..end).ok_or_else(bad)?;
                let len = rest.iter().position(|b| *b == 0).ok_or_else(bad)?;
                out.push(String::from_utf8_lossy(&rest[..len]).into_owned());
                *at += len + 1;
            }
            Ok(out)
        };
        if self.data.get(at..at + 4) != Some(b"SDNA") {
            return Err(bad());
        }
        at += 4;
        tag(&mut at, b"NAME")?;
        let names = strings(&mut at)?;
        tag(&mut at, b"TYPE")?;
        let types = strings(&mut at)?;
        tag(&mut at, b"TLEN")?;
        let sizes: Vec<usize> = (0..types.len()).map(|i| self.u16(at + 2 * i) as usize).collect();
        at += 2 * types.len();
        tag(&mut at, b"STRC")?;
        let count = self.u32(at) as usize;
        at += 4;
        let mut structs = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            if at + 4 > end {
                return Err(bad());
            }
            let kind = self.u16(at) as usize;
            let n = self.u16(at + 2) as usize;
            at += 4;
            let mut offset = 0;
            let mut fields = Vec::with_capacity(n);
            for _ in 0..n {
                if at + 4 > end {
                    return Err(bad());
                }
                let field_kind = self.u16(at) as usize;
                let raw = names.get(self.u16(at + 2) as usize).ok_or_else(bad)?;
                at += 4;
                let pointer = raw.starts_with('*') || raw.starts_with("(*");
                let items: usize = raw
                    .split('[')
                    .skip(1)
                    .filter_map(|s| s.trim_end_matches(']').parse::<usize>().ok())
                    .product();
                let unit = if pointer {
                    self.pointer
                } else {
                    *sizes.get(field_kind).ok_or_else(bad)?
                };
                let name: String = raw
                    .split('[')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !matches!(c, '*' | '(' | ')'))
                    .collect();
                fields.push(Field {
                    name,
                    kind: field_kind,
                    offset,
                    size: unit * items,
                    pointer,
                });
                offset += unit * items;
            }
            structs.push(Struct {
                kind,
                size: *sizes.get(kind).ok_or_else(bad)?,
                fields,
            });
        }
        let by_name = structs
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((types.get(s.kind)?.clone(), i)))
            .collect();
        Ok(Dna {
            types,
            sizes,
            structs,
            by_name,
        })
    }
}

/// Parses a .blend file into a triangle soup of all its mesh objects.
pub fn parse(bytes: &[u8]) -> Result<Mesh, MeshError> {
    let file = File::parse(bytes)?;
    // OB_MESH
    let objects: Vec<View> = file
        .ids(b"OB", "Object")
        .filter(|ob| ob.int(&["type"]) == Some(1))
        .collect();
    let (shown, hidden): (Vec<View>, Vec<View>) = objects.iter().partition(|ob| !helper(ob));
    // By address: objects sharing a mesh refer to the same data-block.
    let mut meshes: HashMap<u64, Option<Geometry>> = HashMap::new();
    let mut out = Mesh::default();
    // Hidden objects only when nothing else has geometry.
    for list in [shown, hidden] {
        for ob in list {
            let data = ob.ptr(&["data"]);
            let geometry = meshes.entry(data.addr).or_insert_with(|| {
                let me = file.structs(data, "Mesh").into_iter().next()?;
                geometry(&file, me)
            });
            if let Some(g) = geometry {
                g.emit(&world(&file, ob, 0), &mut out);
            }
        }
        if !out.positions.is_empty() {
            return Ok(out);
        }
    }
    // A library of meshes without objects, e.g. an asset file.
    if objects.is_empty() {
        for me in file.ids(b"ME", "Mesh") {
            if let Some(g) = geometry(&file, me) {
                g.emit(&IDENTITY, &mut out);
            }
        }
    }
    if out.positions.is_empty() {
        return Err(MeshError::Empty);
    }
    Ok(out)
}

/// Objects Blender does not draw as solids: disabled in viewports or renders, or
/// drawn as bounds or wire, like boolean cutters.
fn helper(ob: &View) -> bool {
    let disabled = ob.int(&["restrictflag", "visibility_flag"]).unwrap_or(0) & (1 | 4) != 0;
    disabled || matches!(ob.int(&["dt"]), Some(1 | 2))
}

/// A struct in the file: where it starts and its layout.
#[derive(Clone, Copy)]
struct View<'a> {
    file: &'a File,
    at: usize,
    layout: &'a Struct,
    /// Where pointers read from it are resolved.
    scope: usize,
}

impl File {
    fn layout(&self, name: &str) -> Option<&Struct> {
        self.dna.by_name.get(name).map(|&i| &self.dna.structs[i])
    }

    fn block(&self, p: Ptr) -> Option<&Block> {
        if p.is_null() {
            return None;
        }
        let index = self
            .data_blocks
            .get(&(p.scope, p.addr))
            .or_else(|| self.ids.get(&p.addr))?;
        Some(&self.blocks[*index])
    }

    /// Name of the struct type a block holds.
    fn block_type(&self, block: &Block) -> Option<&str> {
        let s = self.dna.structs.get(block.sdna)?;
        self.dna.types.get(s.kind).map(String::as_str)
    }

    /// The `name` structs stored at `p`, as many as the block holds.
    fn structs(&self, p: Ptr, name: &str) -> Vec<View<'_>> {
        let (Some(block), Some(layout)) = (self.block(p), self.layout(name)) else {
            return Vec::new();
        };
        if layout.size == 0 {
            return Vec::new();
        }
        (0..block.len / layout.size)
            .map(|i| View {
                file: self,
                at: block.start + i * layout.size,
                layout,
                scope: block.scope,
            })
            .collect()
    }

    /// Top-level data-blocks with this code, e.g. every object.
    fn ids<'a>(&'a self, code: &'a [u8; 2], name: &str) -> impl Iterator<Item = View<'a>> {
        let layout = self.layout(name);
        self.blocks
            .iter()
            .filter(move |b| b.code[..2] == code[..] && b.code[2..] == [0, 0])
            .filter_map(move |b| {
                let layout = layout?;
                (self.block_type(b) == Some(name) && b.len >= layout.size).then_some(View {
                    file: self,
                    at: b.start,
                    layout,
                    scope: b.scope,
                })
            })
    }

    /// Where the block at `p` starts and how long it is.
    fn data_at(&self, p: Ptr) -> Option<(usize, usize)> {
        self.block(p).map(|b| (b.start, b.len))
    }

    /// One field of each of the first `count` structs of the array at `p`, read
    /// without looking the field up again for every struct.
    fn column(&self, p: Ptr, name: &str, field: &str, count: usize) -> Option<Column> {
        let block = self.block(p)?;
        let layout = self.layout(name)?;
        let f = layout.fields.iter().find(|f| f.name == field)?;
        if layout.size == 0 || block.len / layout.size < count || f.size < 4 {
            return None;
        }
        Some(Column {
            start: block.start + f.offset,
            stride: layout.size,
        })
    }

    /// `count` float triples at `p`.
    fn vec3s(&self, p: Ptr, count: usize) -> Option<Vec<Vec3>> {
        let (start, len) = self.data_at(p)?;
        if len / 12 < count {
            return None;
        }
        Some(
            (0..count)
                .map(|i| {
                    let at = start + i * 12;
                    [self.f32(at), self.f32(at + 4), self.f32(at + 8)]
                })
                .collect(),
        )
    }

    /// `count` 32-bit integers at `p`.
    fn ints(&self, p: Ptr, count: usize) -> Option<Vec<i64>> {
        let (start, len) = self.data_at(p)?;
        if len / 4 < count {
            return None;
        }
        Some(
            (0..count)
                .map(|i| self.u32(start + i * 4) as i32 as i64)
                .collect(),
        )
    }

    /// A NUL-terminated string stored in its own block.
    fn c_string(&self, p: Ptr) -> Option<&[u8]> {
        let (start, len) = self.data_at(p)?;
        let bytes = &self.data[start..start + len];
        Some(&bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(len)])
    }
}

impl<'a> View<'a> {
    /// The first of `names` the struct has; fields were renamed across versions.
    fn field(&self, names: &[&str]) -> Option<&'a Field> {
        names
            .iter()
            .find_map(|n| self.layout.fields.iter().find(|f| f.name == *n))
    }

    fn int(&self, names: &[&str]) -> Option<i64> {
        let f = self.field(names).filter(|f| !f.pointer)?;
        let at = self.at + f.offset;
        let file = self.file;
        Some(match file.dna.sizes.get(f.kind)? {
            1 => file.data.get(at).copied()? as i8 as i64,
            2 => file.u16(at) as i16 as i64,
            4 => file.u32(at) as i32 as i64,
            8 => file.u64(at) as i64,
            _ => return None,
        })
    }

    fn count(&self, names: &[&str]) -> usize {
        self.int(names).and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
    }

    fn ptr(&self, names: &[&str]) -> Ptr {
        let addr = match self.field(names) {
            Some(f) if f.pointer => self.file.ptr(self.at + f.offset),
            _ => 0,
        };
        Ptr {
            scope: self.scope,
            addr,
        }
    }

    fn floats<const N: usize>(&self, names: &[&str]) -> Option<[f32; N]> {
        let f = self
            .field(names)
            .filter(|f| !f.pointer && f.size >= 4 * N && self.file.dna.types[f.kind] == "float")?;
        Some(std::array::from_fn(|i| self.file.f32(self.at + f.offset + 4 * i)))
    }

    /// A struct embedded in this one.
    fn sub(&self, names: &[&str], name: &str) -> Option<View<'a>> {
        let f = self
            .field(names)
            .filter(|f| !f.pointer && self.file.dna.types[f.kind] == name)?;
        Some(View {
            file: self.file,
            at: self.at + f.offset,
            layout: self.file.layout(name)?,
            scope: self.scope,
        })
    }

    /// An embedded, NUL-terminated character array.
    fn chars(&self, names: &[&str]) -> &'a [u8] {
        let Some(f) = self.field(names).filter(|f| !f.pointer) else {
            return &[];
        };
        let bytes = self
            .file
            .data
            .get(self.at + f.offset..self.at + f.offset + f.size)
            .unwrap_or_default();
        &bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())]
    }
}

/// Where a field sits in each struct of an array.
struct Column {
    start: usize,
    stride: usize,
}

impl Column {
    fn at(&self, i: usize) -> usize {
        self.start + i * self.stride
    }
}

/// A mesh's vertices and triangles (as vertex indices).
struct Geometry {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
}

impl Geometry {
    fn emit(&self, m: &Mat4, out: &mut Mesh) {
        let placed: Vec<Vec3> = self.positions.iter().map(|p| transform(m, p)).collect();
        out.positions.reserve(self.triangles.len() * 9);
        for t in &self.triangles {
            for &i in t {
                out.positions.extend_from_slice(&placed[i as usize]);
            }
        }
    }
}

/// Custom data blocks of a mesh, by domain.
const VERT_DATA: &[&str] = &["vdata", "vert_data"];
const CORNER_DATA: &[&str] = &["ldata", "corner_data"];

fn geometry(file: &File, me: View) -> Option<Geometry> {
    let verts = me.count(&["totvert", "verts_num"]);
    let faces = me.count(&["totpoly", "faces_num", "polys_num"]);
    let corners = me.count(&["totloop", "corners_num"]);
    if verts == 0 {
        return None;
    }

    let positions = match attribute(file, me, VERT_DATA, b"position") {
        Some(p) => file.vec3s(p, verts)?,
        None => {
            let co = file.column(me.ptr(&["mvert"]), "MVert", "co", verts)?;
            (0..verts)
                .map(|i| {
                    let at = co.at(i);
                    [file.f32(at), file.f32(at + 4), file.f32(at + 8)]
                })
                .collect()
        }
    };

    // Each face as a range of corners.
    let offsets = me.ptr(&["face_offset_indices", "poly_offset_indices"]);
    let (corner_verts, ranges): (Vec<i64>, Vec<(i64, i64)>) = if !offsets.is_null() {
        let offsets = file.ints(offsets, faces + 1)?;
        let corner_verts = match attribute(file, me, CORNER_DATA, b".corner_vert") {
            Some(p) => file.ints(p, corners)?,
            None => loops(file, me, corners)?,
        };
        (corner_verts, offsets.windows(2).map(|w| (w[0], w[1])).collect())
    } else if faces > 0 {
        let start = file.column(me.ptr(&["mpoly"]), "MPoly", "loopstart", faces)?;
        let len = file.column(me.ptr(&["mpoly"]), "MPoly", "totloop", faces)?;
        let ranges = (0..faces)
            .map(|i| {
                let s = file.u32(start.at(i)) as i32 as i64;
                (s, s + file.u32(len.at(i)) as i32 as i64)
            })
            .collect();
        (loops(file, me, corners)?, ranges)
    } else {
        return None;
    };

    if corner_verts.iter().any(|&v| v < 0 || v as usize >= verts) {
        return None;
    }
    let mut triangles = Vec::with_capacity(corners.saturating_sub(2 * faces));
    for (start, end) in ranges {
        let p = corner_verts.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)?;
        // Polygons are split into a fan around their first corner.
        for i in 1..p.len().saturating_sub(1) {
            triangles.push([p[0] as u32, p[i] as u32, p[i + 1] as u32]);
        }
    }
    (!triangles.is_empty()).then_some(Geometry { positions, triangles })
}

/// The vertex of each face corner, from `MLoop`.
fn loops(file: &File, me: View, corners: usize) -> Option<Vec<i64>> {
    let v = file.column(me.ptr(&["mloop"]), "MLoop", "v", corners)?;
    Some((0..corners).map(|i| file.u32(v.at(i)) as i32 as i64).collect())
}

/// Where a named attribute's values are: in the attribute storage (4.5 onward) or
/// in a custom data layer.
fn attribute(file: &File, me: View, data: &[&str], name: &[u8]) -> Option<Ptr> {
    if let Some(storage) = me.sub(&["attribute_storage"], "AttributeStorage") {
        let count = storage.count(&["dna_attributes_num"]);
        for a in file
            .structs(storage.ptr(&["dna_attributes"]), "Attribute")
            .iter()
            .take(count)
        {
            if file.c_string(a.ptr(&["name"])) != Some(name) {
                continue;
            }
            // Arrays only: a single value shared by every element is of no use here.
            let data = a.ptr(&["data"]);
            if file.block(data).and_then(|b| file.block_type(b)) == Some("AttributeArray")
                && let Some(array) = file.structs(data, "AttributeArray").first()
            {
                return Some(array.ptr(&["data"])).filter(|p| !p.is_null());
            }
        }
    }
    custom_layers(file, me, data)
        .find(|l| l.chars(&["name"]) == name)
        .map(|l| l.ptr(&["data"]))
        .filter(|p| !p.is_null())
}

fn custom_layers<'a>(file: &'a File, me: View<'a>, data: &[&str]) -> impl Iterator<Item = View<'a>> {
    let layers = me.sub(data, "CustomData").map(|cd| {
        let count = cd.count(&["totlayer"]);
        let mut list = file.structs(cd.ptr(&["layers"]), "CustomDataLayer");
        list.truncate(count);
        list
    });
    layers.into_iter().flatten()
}

/// Column-major, as Blender stores it: `m[column][row]`.
type Mat4 = [[f32; 4]; 4];

const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

fn transform(m: &Mat4, p: &Vec3) -> Vec3 {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

/// An object's placement in the world, through its parents.
fn world(file: &File, ob: View, depth: usize) -> Mat4 {
    let local = local(ob);
    let parent = ob.ptr(&["parent"]);
    // Bounded in case of a damaged file with a parent loop.
    if parent.is_null() || depth > 64 {
        return local;
    }
    let Some(p) = file.structs(parent, "Object").into_iter().next() else {
        return local;
    };
    let inverse = ob.floats::<16>(&["parentinv"]).map_or(IDENTITY, matrix);
    let mut parent = world(file, p, depth + 1);
    // PARBONE: parented to a bone of an armature.
    if ob.int(&["partype"]) == Some(7) {
        parent = mul(&parent, &bone(file, p, ob.chars(&["parsubstr"])));
    }
    mul(&mul(&parent, &inverse), &local)
}

fn matrix(f: [f32; 16]) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| f[c * 4 + r]))
}

/// Rest position of the named bone of an armature, moved to the bone's tail as
/// Blender does for children of a bone. The rest position, not the pose: meshes
/// deformed by the armature are shown undeformed, and their attached parts must
/// stay with them.
fn bone(file: &File, armature: View, name: &[u8]) -> Mat4 {
    let Some(data) = file
        .structs(armature.ptr(&["data"]), "bArmature")
        .into_iter()
        .next()
    else {
        return IDENTITY;
    };
    let mut stack: Vec<Ptr> = data
        .sub(&["bonebase"], "ListBase")
        .map_or(Vec::new(), |list| vec![list.ptr(&["first"])]);
    // Bounded in case of a damaged file with a loop.
    let mut visited = 0;
    while let Some(addr) = stack.pop() {
        visited += 1;
        if visited > 100_000 {
            break;
        }
        let Some(bone) = file.structs(addr, "Bone").into_iter().next() else {
            continue;
        };
        if bone.chars(&["name"]) == name {
            let Some(mut m) = bone.floats::<16>(&["arm_mat"]).map(matrix) else {
                break;
            };
            let length = bone.floats::<1>(&["length"]).map_or(0.0, |l| l[0]);
            for r in 0..3 {
                m[3][r] += m[1][r] * length;
            }
            return m;
        }
        stack.push(bone.ptr(&["next"]));
        if let Some(children) = bone.sub(&["childbase"], "ListBase") {
            stack.push(children.ptr(&["first"]));
        }
    }
    IDENTITY
}

/// Location, rotation and scale (with their deltas) as one matrix.
fn local(ob: View) -> Mat4 {
    let v3 = |names: &[&str], default: f32| ob.floats::<3>(names).unwrap_or([default; 3]);
    let loc = v3(&["loc"], 0.0);
    let dloc = v3(&["dloc"], 0.0);
    let scale = v3(&["size", "scale"], 1.0);
    let mut dscale = v3(&["dscale"], 1.0);
    if dscale == [0.0; 3] {
        dscale = [1.0; 3];
    }
    let mode = ob.int(&["rotmode"]).unwrap_or(1);
    let rotation = match mode {
        // Axis and angle.
        -1 => {
            let rot = axis_angle(
                v3(&["rotAxis"], 0.0),
                ob.floats::<1>(&["rotAngle"]).unwrap_or([0.0])[0],
            );
            let delta = axis_angle(
                v3(&["drotAxis"], 0.0),
                ob.floats::<1>(&["drotAngle"]).unwrap_or([0.0])[0],
            );
            mul3(&delta, &rot)
        }
        // Quaternion.
        0 => {
            let q = ob.floats::<4>(&["quat"]).unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let dq = ob.floats::<4>(&["dquat"]).unwrap_or([1.0, 0.0, 0.0, 0.0]);
            mul3(&quaternion(dq), &quaternion(q))
        }
        _ => mul3(&euler(v3(&["drot"], 0.0), mode), &euler(v3(&["rot"], 0.0), mode)),
    };
    let mut m = IDENTITY;
    for c in 0..3 {
        for r in 0..3 {
            m[c][r] = rotation[c][r] * scale[c] * dscale[c];
        }
        m[3][c] = loc[c] + dloc[c];
    }
    m
}

/// Column-major 3×3.
type Mat3 = [[f32; 3]; 3];

fn mul3(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..3).map(|k| a[k][r] * b[c][k]).sum()))
}

/// Euler angles applied in the order `mode` names: 1 XYZ (X first), 2 XZY, 3 YXZ,
/// 4 YZX, 5 ZXY, 6 ZYX.
fn euler(angles: Vec3, mode: i64) -> Mat3 {
    let axis = |i: usize| -> Mat3 {
        let (s, c) = angles[i].sin_cos();
        let mut m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let (a, b) = ((i + 1) % 3, (i + 2) % 3);
        m[a][a] = c;
        m[a][b] = s;
        m[b][a] = -s;
        m[b][b] = c;
        m
    };
    let order = match mode {
        2 => [0, 2, 1],
        3 => [1, 0, 2],
        4 => [1, 2, 0],
        5 => [2, 0, 1],
        6 => [2, 1, 0],
        _ => [0, 1, 2],
    };
    mul3(&axis(order[2]), &mul3(&axis(order[1]), &axis(order[0])))
}

/// Rotation of a quaternion stored as `[w, x, y, z]`, normalized first.
fn quaternion(q: [f32; 4]) -> Mat3 {
    let n = q.iter().map(|c| c * c).sum::<f32>().sqrt();
    // Also catches NaN.
    if n.is_nan() || n <= 1e-12 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let [w, x, y, z] = q.map(|c| c / n);
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

fn axis_angle(axis: Vec3, angle: f32) -> Mat3 {
    let n = axis.iter().map(|c| c * c).sum::<f32>().sqrt();
    // Also catches NaN.
    if n.is_nan() || n <= 1e-12 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let (s, c) = (angle * 0.5).sin_cos();
    quaternion([c, axis[0] / n * s, axis[1] / n * s, axis[2] / n * s])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Bounds, TriangleSource};

    fn sample(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/blend")
            .join(name);
        std::fs::read(path).unwrap()
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    #[test]
    fn reads_files_from_blender_2_7_to_5() {
        for (name, triangles, size) in [
            ("shared_mesh_278.blend", 24, [6.0, 2.828427, 2.828427]),
            // The cube on the bone sits at the bone's rest position, not its pose.
            ("bone_parent_303.blend", 198, [16.966137, 2.000001, 6.529297]),
            ("cube_405.blend", 12, [2.0, 2.0, 2.0]),
            // Without the cube disabled in viewports. Its DATA blocks reuse the
            // addresses of the other meshes' ones.
            ("visibility_504.blend", 2392, [13.951057, 2.5, 2.0]),
        ] {
            let mesh = parse(&sample(name)).unwrap();
            let got = Bounds::of(&mesh).size();
            assert_eq!(mesh.triangle_count(), triangles, "{name}");
            assert!(close(got, size), "{name}: {got:?}");
        }
    }

    #[test]
    fn placement_matches_the_matrices_older_files_store() {
        // Files before 4.x still store each object's final matrix; newer ones only
        // its location, rotation and scale, from which the placement is computed.
        for name in ["shared_mesh_278.blend", "bone_parent_303.blend"] {
            let file = File::parse(&sample(name)).unwrap();
            let mut checked = 0;
            for ob in file.ids(b"OB", "Object") {
                // Bone children are placed at the rest position, the matrix at the pose.
                if ob.int(&["partype"]) == Some(7) {
                    continue;
                }
                let stored = matrix(ob.floats::<16>(&["obmat"]).unwrap());
                let computed = world(&file, ob, 0);
                for c in 0..4 {
                    for r in 0..4 {
                        assert!((stored[c][r] - computed[c][r]).abs() < 1e-4, "{name}");
                    }
                }
                checked += 1;
            }
            assert!(checked >= 2, "{name}");
        }
    }

    #[test]
    fn rotations() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let x = [1.0, 0.0, 0.0];
        let turn = |m: Mat3| -> Vec3 { std::array::from_fn(|r| (0..3).map(|c| m[c][r] * x[c]).sum()) };
        assert!(close(turn(euler([0.0, 0.0, quarter], 1)), [0.0, 1.0, 0.0]));
        // XYZ turns about X first: X stays put, then Z turns it to Y.
        assert!(close(turn(euler([quarter, 0.0, quarter], 1)), [0.0, 1.0, 0.0]));
        // ZYX turns about Z first: X goes to Y, then X turns it to Z.
        assert!(close(turn(euler([quarter, 0.0, quarter], 6)), [0.0, 0.0, 1.0]));
        let half = quarter / 2.0;
        assert!(close(
            turn(quaternion([half.cos(), 0.0, 0.0, half.sin()])),
            [0.0, 1.0, 0.0]
        ));
        assert!(close(turn(axis_angle([0.0, 0.0, 2.0], quarter)), [0.0, 1.0, 0.0]));
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let message = |bytes: &[u8]| parse(bytes).unwrap_err().to_string();
        assert!(message(b"solid cube").contains("not a Blender file"));
        assert_eq!(message(b"BLENDER-v279"), "file is truncated");
        assert!(message(b"BLENDER?v279").contains("unsupported Blender file header"));
        assert!(message(&[0x28, 0xb5, 0x2f, 0xfd, 1, 2, 3]).contains("zstd"));
        assert!(message(&[0x1f, 0x8b, 1, 2, 3]).contains("gzip"));

        let whole = decompress(&sample("visibility_504.blend")).unwrap();
        assert_eq!(message(&whole[..whole.len() / 2]), "file is truncated");
        // No DNA1 catalogue: only the header and the end marker.
        let mut bare = whole[..17].to_vec();
        bare.extend_from_slice(b"ENDB");
        bare.resize(17 + 32, 0);
        assert!(message(&bare).contains("DNA1"));
    }
}
