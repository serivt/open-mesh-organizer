//! RAR 5 archives: header parsing and the LZ + Huffman decoder with its filters.
//!
//! The format of the headers is documented by RARLAB (technote "RAR 5.0 archive
//! format"); the compression algorithm is not. The decoder follows libarchive's
//! clean-room reader (`archive_read_support_format_rar5.c`, BSD-2-Clause, Copyright
//! (c) 2018 Grzegorz Antoniak), not the UnRAR source, whose license forbids using it
//! to build compatible archivers.
//!
//! Not supported: RAR 4 and older, encryption, multi-volume archives, entries that
//! continue from another volume and the RAR 7 algorithm (dictionaries over 4 GB).

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const SIGNATURE: &[u8; 8] = b"Rar!\x1a\x07\x01\x00";
const SIGNATURE_RAR4: &[u8; 7] = b"Rar!\x1a\x07\x00";
const MAX_HEADER: u64 = 2 << 20;
/// The largest window kept in memory; the format allows up to 4 GB.
const MAX_WINDOW: u64 = 1 << 30;

/// A file with data in the archive, in archive order.
#[derive(Debug, Clone)]
pub(super) struct RarEntry {
    pub name: String,
    pub size: u64,
    packed: u64,
    offset: u64,
    crc: Option<u32>,
    method: u8,
    dictionary: u64,
    /// Continues the decoder state of the previous entry.
    solid: bool,
    encrypted: bool,
    /// Split across volumes or a link to another entry: nothing to read here.
    unreadable: bool,
}

impl RarEntry {
    pub fn readable(&self) -> bool {
        !self.unreadable && !self.encrypted
    }

    /// Holds data of its own in this archive, even if it needs a password.
    pub fn has_data(&self) -> bool {
        !self.unreadable
    }
}

/// Every file entry of the archive, readable or not. Directories are left out.
pub(super) fn entries(path: &Path) -> io::Result<Vec<RarEntry>> {
    let mut file = BufReader::new(File::open(path)?);
    let len = file.get_ref().metadata()?.len();
    let mut signature = [0u8; 8];
    file.read_exact(&mut signature)
        .map_err(|_| damaged("not a RAR archive"))?;
    if &signature != SIGNATURE {
        if signature.starts_with(SIGNATURE_RAR4) {
            return Err(io::Error::other("RAR 4 archives are not supported"));
        }
        return Err(damaged("not a RAR archive"));
    }
    let mut out = Vec::new();
    let mut pos = 8u64;
    while pos < len {
        file.seek(SeekFrom::Start(pos))?;
        let mut crc = [0u8; 4];
        file.read_exact(&mut crc)
            .map_err(|_| damaged("truncated header"))?;
        let mut size_bytes = Vec::with_capacity(4);
        let size = read_var_from(&mut file, &mut size_bytes)?;
        if size == 0 || size > MAX_HEADER {
            return Err(damaged("bad header size"));
        }
        let mut header = vec![0u8; size as usize];
        file.read_exact(&mut header)
            .map_err(|_| damaged("truncated header"))?;
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&size_bytes);
        hasher.update(&header);
        if hasher.finalize() != u32::from_le_bytes(crc) {
            return Err(damaged("header checksum mismatch"));
        }
        let data_offset = pos + 4 + size_bytes.len() as u64 + size;
        let mut h = Cursor::new(&header);
        let kind = h.var()?;
        let flags = h.var()?;
        let extra_size = if flags & 0x1 != 0 { h.var()? } else { 0 };
        let data_size = if flags & 0x2 != 0 { h.var()? } else { 0 };
        let extra_start = header
            .len()
            .checked_sub(extra_size as usize)
            .ok_or_else(|| damaged("bad extra area"))?;
        match kind {
            // Main header: nothing needed from it.
            1 => {}
            2 => {
                let entry = file_header(&mut h, &header[extra_start..], flags, data_size, data_offset)?;
                if let Some(entry) = entry {
                    out.push(entry);
                }
            }
            // Service header (comments, quick open data): skipped with its data.
            3 => {}
            4 => return Err(io::Error::other("the archive is password-protected")),
            5 => break,
            _ if flags & 0x4 != 0 => {}
            _ => return Err(damaged("unknown header")),
        }
        pos = data_offset
            .checked_add(data_size)
            .filter(|&end| end <= len)
            .ok_or_else(|| damaged("truncated data"))?;
    }
    Ok(out)
}

fn file_header(
    h: &mut Cursor,
    extra: &[u8],
    flags: u64,
    packed: u64,
    offset: u64,
) -> io::Result<Option<RarEntry>> {
    let file_flags = h.var()?;
    let size = h.var()?;
    let _attributes = h.var()?;
    if file_flags & 0x2 != 0 {
        h.u32()?;
    }
    let crc = if file_flags & 0x4 != 0 {
        Some(h.u32()?)
    } else {
        None
    };
    let info = h.var()?;
    let _host = h.var()?;
    let name_len = h.var()? as usize;
    let name = h.bytes(name_len)?;
    if file_flags & 0x1 != 0 {
        return Ok(None);
    }
    let mut encrypted = false;
    let mut linked = false;
    let mut e = Cursor::new(extra);
    while !e.done() {
        let record = e.var()? as usize;
        let body = e.bytes(record)?;
        match Cursor::new(body).var()? {
            1 => encrypted = true,
            5 => linked = true,
            _ => {}
        }
    }
    // Split before/after: part of the data lives in another volume.
    let split = flags & 0x18 != 0;
    let version = info & 0x3f;
    Ok(Some(RarEntry {
        name: String::from_utf8_lossy(name).into_owned(),
        size,
        packed,
        offset,
        crc,
        method: ((info >> 7) & 7) as u8,
        dictionary: 0x20000 << ((info >> 10) & 15),
        solid: info & 0x40 != 0,
        encrypted,
        // An unknown size (0x8) cannot be bounded, and only version 0 is known.
        unreadable: split || linked || file_flags & 0x8 != 0 || version != 0,
    }))
}

/// The data of the readable entry `name`, at most `max` bytes. In a solid archive
/// every entry before it in its run is decoded too.
pub(super) fn read(path: &Path, name: &str, max: u64) -> io::Result<Vec<u8>> {
    let all = entries(path)?;
    let Some(target) = all.iter().rposition(|e| e.name == name) else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "not found in the archive",
        ));
    };
    let entry = &all[target];
    if entry.encrypted {
        return Err(io::Error::other("the archive is password-protected"));
    }
    if entry.unreadable {
        return Err(io::Error::other("this RAR entry is not supported"));
    }
    if entry.size > max {
        return Err(io::Error::other("the file inside the archive is too large"));
    }
    let mut file = BufReader::new(File::open(path)?);
    if entry.method == 0 {
        return unstore(&mut file, entry);
    }
    // Stored entries never touch the decoder, so they neither start nor break a run.
    let compressed = |e: &RarEntry| e.method != 0;
    let mut first = target;
    if entry.solid {
        while first > 0 && (!compressed(&all[first]) || all[first].solid) {
            first -= 1;
        }
    }
    let run: Vec<&RarEntry> = all[first..=target].iter().filter(|e| compressed(e)).collect();
    if run.iter().any(|e| !e.readable()) {
        return Err(io::Error::other(
            "an earlier entry of this solid archive cannot be read",
        ));
    }
    let total: u64 = run.iter().map(|e| e.size).sum();
    let dictionary = run.iter().map(|e| e.dictionary).max().unwrap_or(0);
    // Back-references never reach before the start of the run, so a run smaller
    // than the dictionary needs only a window as large as the run.
    let window = dictionary.min(total.max(1).next_power_of_two()).max(1 << 18);
    if window > MAX_WINDOW {
        return Err(io::Error::other("the archive's dictionary is too large"));
    }
    let mut unpacker = Unpacker::new(window as usize, dictionary);
    let mut data = Vec::new();
    for (i, e) in run.iter().enumerate() {
        let wanted = i == run.len() - 1;
        file.seek(SeekFrom::Start(e.offset))?;
        let mut input = (&mut file).take(e.packed);
        data = unpacker.unpack(&mut input, e.size, wanted)?;
    }
    check_crc(entry, &data)?;
    Ok(data)
}

fn unstore(file: &mut BufReader<File>, entry: &RarEntry) -> io::Result<Vec<u8>> {
    if entry.packed != entry.size {
        return Err(damaged("wrong file size"));
    }
    file.seek(SeekFrom::Start(entry.offset))?;
    let mut data = Vec::with_capacity(entry.size as usize);
    file.take(entry.size).read_to_end(&mut data)?;
    if data.len() as u64 != entry.size {
        return Err(damaged("truncated data"));
    }
    check_crc(entry, &data)?;
    Ok(data)
}

fn check_crc(entry: &RarEntry, data: &[u8]) -> io::Result<()> {
    match entry.crc {
        Some(crc) if crc32fast::hash(data) != crc => Err(damaged("checksum mismatch")),
        _ => Ok(()),
    }
}

fn damaged(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the archive is damaged: {what}"),
    )
}

/// RAR's variable-length integer: 7 bits per byte, low bits first.
fn read_var_from(r: &mut impl Read, raw: &mut Vec<u8>) -> io::Result<u64> {
    let mut value = 0u64;
    for i in 0..10 {
        let mut b = [0u8];
        r.read_exact(&mut b).map_err(|_| damaged("truncated header"))?;
        raw.push(b[0]);
        value |= u64::from(b[0] & 0x7f).checked_shl(7 * i).unwrap_or(0);
        if b[0] & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(damaged("bad number"))
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn var(&mut self) -> io::Result<u64> {
        let mut raw = Vec::new();
        let rest = self.data.get(self.pos..).unwrap_or_default();
        let value = read_var_from(&mut &rest[..], &mut raw)?;
        self.pos += raw.len();
        Ok(value)
    }

    fn bytes(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len());
        let end = end.ok_or_else(|| damaged("truncated header"))?;
        let bytes = &self.data[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
}

// --- Decoder -------------------------------------------------------------------

const NC: usize = 306;
const DC: usize = 64;
const LDC: usize = 16;
const RC: usize = 44;
const BC: usize = 20;
const MAX_FILTERS: usize = 8192;
const MAX_FILTER_LEN: u32 = 0x400000;
/// Bytes past the end of a block that the bit reader may look at.
const PADDING: usize = 8;

/// A canonical Huffman decoding table with a lookup table for short codes.
struct Table {
    size: usize,
    decode_len: [u32; 16],
    decode_pos: [u32; 16],
    quick_bits: u32,
    quick_len: Vec<u8>,
    quick_num: Vec<u16>,
    decode_num: Vec<u16>,
}

impl Table {
    fn new(lengths: &[u8]) -> io::Result<Table> {
        let size = lengths.len();
        let mut counts = [0u32; 16];
        for &l in lengths {
            counts[(l & 15) as usize] += 1;
        }
        counts[0] = 0;
        let mut limit = 0u32;
        for &c in &counts[1..] {
            limit = (limit + c) << 1;
        }
        if limit > 65536 {
            return Err(damaged("bad Huffman table"));
        }
        let quick_bits = if size == NC { 10 } else { 7 };
        let mut t = Table {
            size,
            decode_len: [0; 16],
            decode_pos: [0; 16],
            quick_bits,
            quick_len: vec![0; 1 << quick_bits],
            quick_num: vec![0; 1 << quick_bits],
            decode_num: vec![0; size],
        };
        let mut upper = 0u32;
        for i in 1..16 {
            upper += counts[i];
            t.decode_len[i] = upper << (16 - i);
            t.decode_pos[i] = t.decode_pos[i - 1] + counts[i - 1];
            upper <<= 1;
        }
        let mut next = t.decode_pos;
        for (symbol, &l) in lengths.iter().enumerate() {
            let l = (l & 15) as usize;
            if l > 0 {
                t.decode_num[next[l] as usize] = symbol as u16;
                next[l] += 1;
            }
        }
        let mut len = 1usize;
        for code in 0..(1u32 << quick_bits) {
            let field = code << (16 - quick_bits);
            while len < 16 && field >= t.decode_len[len] {
                len += 1;
            }
            t.quick_len[code as usize] = len as u8;
            let dist = (field - t.decode_len[len - 1]) >> (16 - len);
            let pos = (t.decode_pos[len & 15] + dist) as usize;
            if len < 16 && pos < size {
                t.quick_num[code as usize] = t.decode_num[pos];
            }
        }
        Ok(t)
    }
}

struct Tables {
    literal: Table,
    distance: Table,
    low_distance: Table,
    repeat: Table,
}

/// Reads bits, most significant first, from a block padded with zeros.
struct Bits {
    data: Vec<u8>,
    /// Size of the block without the padding.
    size: usize,
    pos: usize,
    bit: u32,
}

impl Bits {
    fn check(&self) -> io::Result<()> {
        if self.pos >= self.size {
            return Err(damaged("unexpected end of data"));
        }
        Ok(())
    }

    fn peek16(&self) -> io::Result<u32> {
        self.check()?;
        let d = &self.data[self.pos..];
        let v = u32::from(d[0]) << 16 | u32::from(d[1]) << 8 | u32::from(d[2]);
        Ok((v >> (8 - self.bit)) & 0xffff)
    }

    fn peek32(&self) -> io::Result<u32> {
        self.check()?;
        let d = &self.data[self.pos..];
        let v = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
        Ok((v << self.bit) | (u32::from(d[4]) >> (8 - self.bit)))
    }

    fn skip(&mut self, n: u32) {
        let bits = self.bit + n;
        self.pos += (bits >> 3) as usize;
        self.bit = bits & 7;
    }

    /// Reads 1 to 16 bits.
    fn read(&mut self, n: u32) -> io::Result<u32> {
        let v = self.peek16()? >> (16 - n);
        self.skip(n);
        Ok(v)
    }

    fn decode(&mut self, t: &Table) -> io::Result<usize> {
        let field = self.peek16()? & 0xfffe;
        if field < t.decode_len[t.quick_bits as usize] {
            let code = (field >> (16 - t.quick_bits)) as usize;
            self.skip(u32::from(t.quick_len[code]));
            return Ok(usize::from(t.quick_num[code]));
        }
        let first = t.quick_bits as usize + 1;
        let bits = (first..15).find(|&i| field < t.decode_len[i]).unwrap_or(15);
        self.skip(bits as u32);
        let dist = field.saturating_sub(t.decode_len[bits - 1]) >> (16 - bits);
        let pos = (t.decode_pos[bits] + dist) as usize;
        Ok(usize::from(if pos < t.size {
            t.decode_num[pos]
        } else {
            t.decode_num[0]
        }))
    }
}

#[derive(Clone, Copy)]
enum FilterKind {
    Delta(usize),
    E8,
    E8E9,
    Arm,
}

struct Filter {
    kind: FilterKind,
    /// Offset in the file being unpacked.
    start: u64,
    len: u32,
}

/// Decoder state that survives from one entry to the next in a solid run.
struct Unpacker {
    window: Vec<u8>,
    mask: u64,
    dictionary: u64,
    /// Position in the window where the current entry starts.
    base: u64,
    tables: Option<Tables>,
    dist_cache: [u64; 4],
    last_len: u64,
}

/// One entry being unpacked.
struct Output {
    size: u64,
    written: u64,
    flushed: u64,
    filters: VecDeque<Filter>,
    filters_end: u64,
    data: Option<Vec<u8>>,
}

impl Unpacker {
    fn new(window: usize, dictionary: u64) -> Self {
        Self {
            window: vec![0; window],
            mask: window as u64 - 1,
            dictionary,
            base: 0,
            tables: None,
            dist_cache: [0; 4],
            last_len: 0,
        }
    }

    /// Decodes one entry. Its data is returned only when `wanted`; otherwise it only
    /// moves the window forward for the next entry of the run.
    fn unpack(&mut self, input: &mut impl Read, size: u64, wanted: bool) -> io::Result<Vec<u8>> {
        let mut out = Output {
            size,
            written: 0,
            flushed: 0,
            filters: VecDeque::new(),
            filters_end: 0,
            data: wanted.then(|| Vec::with_capacity(size as usize)),
        };
        let mut header = [0u8; 2];
        loop {
            if input.read(&mut header[..1])? == 0 {
                break;
            }
            input
                .read_exact(&mut header[1..])
                .map_err(|_| damaged("truncated block"))?;
            let flags = header[0];
            let count = usize::from((flags >> 3) & 7) + 1;
            if count > 3 {
                return Err(damaged("bad block header"));
            }
            let mut size_bytes = [0u8; 4];
            input
                .read_exact(&mut size_bytes[..count])
                .map_err(|_| damaged("truncated block"))?;
            let block_size = u32::from_le_bytes(size_bytes) as usize;
            let check = size_bytes[..3].iter().fold(0x5a ^ flags, |c, b| c ^ b);
            if check != header[1] {
                return Err(damaged("block checksum mismatch"));
            }
            let mut data = vec![0u8; block_size + PADDING];
            input
                .read_exact(&mut data[..block_size])
                .map_err(|_| damaged("truncated block"))?;
            let mut bits = Bits {
                data,
                size: block_size,
                pos: 0,
                bit: 0,
            };
            if flags & 0x80 != 0 {
                self.tables = Some(read_tables(&mut bits)?);
            }
            self.block(&mut bits, u32::from(flags & 7) + 1, &mut out)?;
            if flags & 0x40 != 0 {
                break;
            }
        }
        self.flush(&mut out)?;
        if out.written != size || out.flushed != size {
            return Err(damaged("wrong file size"));
        }
        self.base += size;
        Ok(out.data.unwrap_or_default())
    }

    fn block(&mut self, bits: &mut Bits, last_bits: u32, out: &mut Output) -> io::Result<()> {
        let Some(tables) = self.tables.take() else {
            return Err(damaged("missing Huffman tables"));
        };
        let result = self.symbols(bits, last_bits, &tables, out);
        self.tables = Some(tables);
        result
    }

    fn symbols(&mut self, bits: &mut Bits, last_bits: u32, t: &Tables, out: &mut Output) -> io::Result<()> {
        let half = self.window.len() as u64 / 2;
        loop {
            if out.written - out.flushed > half {
                self.flush(out)?;
            }
            if bits.size == 0
                || bits.pos > bits.size - 1
                || (bits.pos == bits.size - 1 && bits.bit >= last_bits)
            {
                return Ok(());
            }
            let num = bits.decode(&t.literal)?;
            if num < 256 {
                if out.written >= out.size {
                    return Err(damaged("more data than declared"));
                }
                let at = (self.base + out.written) & self.mask;
                self.window[at as usize] = num as u8;
                out.written += 1;
            } else if num >= 262 {
                let mut len = code_length(bits, num - 262)?;
                let slot = bits.decode(&t.distance)? as u64;
                let mut dist = 1u64;
                if slot < 4 {
                    dist += slot;
                } else {
                    let dbits = (slot / 2 - 1) as u32;
                    dist += (2 | (slot & 1)) << dbits;
                    if dbits >= 4 {
                        if dbits > 4 {
                            let add = bits.peek32()?;
                            bits.skip(dbits - 4);
                            dist += u64::from(add >> (36 - dbits)) << 4;
                        }
                        dist += bits.decode(&t.low_distance)? as u64;
                    } else {
                        dist += u64::from(bits.read(dbits)?);
                    }
                }
                if dist > 0x100 {
                    len += 1;
                    if dist > 0x2000 {
                        len += 1;
                        if dist > 0x40000 {
                            len += 1;
                        }
                    }
                }
                self.dist_cache.copy_within(0..3, 1);
                self.dist_cache[0] = dist;
                self.last_len = len;
                self.copy(len, dist, out)?;
            } else if num == 256 {
                self.filter(bits, out)?;
            } else if num == 257 {
                if self.last_len != 0 {
                    self.copy(self.last_len, self.dist_cache[0], out)?;
                }
            } else {
                let i = num - 258;
                let dist = self.dist_cache[i];
                self.dist_cache.copy_within(0..i, 1);
                self.dist_cache[0] = dist;
                let slot = bits.decode(&t.repeat)?;
                let len = code_length(bits, slot)?;
                self.last_len = len;
                self.copy(len, dist, out)?;
            }
        }
    }

    fn copy(&mut self, len: u64, dist: u64, out: &mut Output) -> io::Result<()> {
        if len > out.size - out.written {
            return Err(damaged("more data than declared"));
        }
        let start = self.base + out.written;
        for i in start..start + len {
            let from = i.wrapping_sub(dist) & self.mask;
            self.window[(i & self.mask) as usize] = self.window[from as usize];
        }
        out.written += len;
        Ok(())
    }

    fn filter(&mut self, bits: &mut Bits, out: &mut Output) -> io::Result<()> {
        let start = filter_number(bits)?;
        let len = filter_number(bits)?;
        let kind = bits.read(3)?;
        let start = out.written + u64::from(start);
        if !(4..=MAX_FILTER_LEN).contains(&len)
            || u64::from(len) > self.dictionary / 2
            || start < out.filters_end
            || out.filters.len() >= MAX_FILTERS
        {
            return Err(damaged("bad filter"));
        }
        let kind = match kind {
            0 => FilterKind::Delta(bits.read(5)? as usize + 1),
            1 => FilterKind::E8,
            2 => FilterKind::E8E9,
            3 => FilterKind::Arm,
            _ => return Err(damaged("unknown filter")),
        };
        out.filters_end = start + u64::from(len);
        out.filters.push_back(Filter { kind, start, len });
        Ok(())
    }

    /// Emits everything that is unpacked and not waiting for a filter.
    fn flush(&mut self, out: &mut Output) -> io::Result<()> {
        loop {
            let end = match out.filters.front() {
                Some(f) if out.written >= f.start + u64::from(f.len) => {
                    self.emit(out, f.start);
                    let f = out.filters.pop_front().unwrap();
                    let filtered = self.run_filter(&f);
                    if let Some(data) = &mut out.data {
                        data.extend_from_slice(&filtered);
                    }
                    out.flushed += u64::from(f.len);
                    continue;
                }
                Some(f) => f.start.min(out.written),
                None => out.written,
            };
            self.emit(out, end);
            if out.written - out.flushed >= self.window.len() as u64 {
                return Err(damaged("filter larger than the window"));
            }
            return Ok(());
        }
    }

    /// Moves unfiltered window data up to `end` (an offset in the entry) to the output.
    fn emit(&self, out: &mut Output, end: u64) {
        if end <= out.flushed {
            return;
        }
        if let Some(data) = &mut out.data {
            let mut i = out.flushed;
            while i < end {
                let at = ((self.base + i) & self.mask) as usize;
                let n = ((end - i) as usize).min(self.window.len() - at);
                data.extend_from_slice(&self.window[at..at + n]);
                i += n as u64;
            }
        }
        out.flushed = end;
    }

    fn at(&self, offset: u64) -> u8 {
        self.window[((self.base + offset) & self.mask) as usize]
    }

    fn le32(&self, offset: u64) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|k| self.at(offset + k as u64)))
    }

    fn run_filter(&self, f: &Filter) -> Vec<u8> {
        let len = f.len as usize;
        let mut buf: Vec<u8> = (0..f.len as u64).map(|i| self.at(f.start + i)).collect();
        match f.kind {
            FilterKind::Delta(channels) => {
                let mut src = 0u64;
                for channel in 0..channels {
                    let mut prev = 0u8;
                    for dest in (channel..len).step_by(channels) {
                        prev = prev.wrapping_sub(self.at(f.start + src));
                        buf[dest] = prev;
                        src += 1;
                    }
                }
            }
            FilterKind::E8 | FilterKind::E8E9 => {
                const FILE_SIZE: u32 = 0x1000000;
                let e9 = matches!(f.kind, FilterKind::E8E9);
                let mut i = 0usize;
                while i < len - 4 {
                    let b = self.at(f.start + i as u64);
                    i += 1;
                    if b == 0xe8 || (e9 && b == 0xe9) {
                        let offset = ((i as u64 + f.start) % u64::from(FILE_SIZE)) as u32;
                        let addr = self.le32(f.start + i as u64);
                        let new = if addr & 0x8000_0000 != 0 {
                            (addr.wrapping_add(offset) & 0x8000_0000 == 0)
                                .then(|| addr.wrapping_add(FILE_SIZE))
                        } else {
                            (addr.wrapping_sub(FILE_SIZE) & 0x8000_0000 != 0)
                                .then(|| addr.wrapping_sub(offset))
                        };
                        if let Some(new) = new {
                            buf[i..i + 4].copy_from_slice(&new.to_le_bytes());
                        }
                        i += 4;
                    }
                }
            }
            FilterKind::Arm => {
                let mut i = 0usize;
                while i + 3 < len {
                    if self.at(f.start + i as u64 + 3) == 0xeb {
                        let mut offset = self.le32(f.start + i as u64) & 0x00ff_ffff;
                        offset = offset.wrapping_sub(((i as u64 + f.start) / 4) as u32);
                        let new = (offset & 0x00ff_ffff) | 0xeb00_0000;
                        buf[i..i + 4].copy_from_slice(&new.to_le_bytes());
                    }
                    i += 4;
                }
            }
        }
        buf
    }
}

fn code_length(bits: &mut Bits, code: usize) -> io::Result<u64> {
    if code < 8 {
        return Ok(2 + code as u64);
    }
    let lbits = (code / 4 - 1) as u32;
    let base = 2 + ((4 | (code as u64 & 3)) << lbits);
    Ok(base + u64::from(bits.read(lbits)?))
}

fn filter_number(bits: &mut Bits) -> io::Result<u32> {
    let bytes = bits.read(2)? + 1;
    let mut value = 0u32;
    for i in 0..bytes {
        value |= bits.read(8)? << (i * 8);
    }
    Ok(value)
}

fn read_tables(bits: &mut Bits) -> io::Result<Tables> {
    // The bit lengths of the table-of-lengths code: nibbles, with 15 as an escape
    // for runs of zeros.
    let mut lengths = [0u8; BC];
    let mut nibbles = 0usize;
    let nibble = |bits: &Bits, n: &mut usize| -> io::Result<u8> {
        let b = *bits
            .data
            .get(*n / 2)
            .filter(|_| *n / 2 < bits.size)
            .ok_or_else(|| damaged("truncated Huffman table"))?;
        let v = if (*n).is_multiple_of(2) { b >> 4 } else { b & 15 };
        *n += 1;
        Ok(v)
    };
    let mut w = 0;
    while w < BC {
        let v = nibble(bits, &mut nibbles)?;
        if v == 15 {
            let run = nibble(bits, &mut nibbles)?;
            if run == 0 {
                lengths[w] = 15;
                w += 1;
            } else {
                for _ in 0..run as usize + 2 {
                    if w == BC {
                        break;
                    }
                    lengths[w] = 0;
                    w += 1;
                }
            }
        } else {
            lengths[w] = v;
            w += 1;
        }
    }
    bits.pos = nibbles / 2;
    bits.bit = (nibbles % 2 * 4) as u32;
    let bc = Table::new(&lengths)?;

    let mut table = [0u8; NC + DC + LDC + RC];
    let mut i = 0;
    while i < table.len() {
        let num = bits.decode(&bc)?;
        if num < 16 {
            table[i] = num as u8;
            i += 1;
            continue;
        }
        let n = if num % 2 == 0 {
            bits.read(3)? + 3
        } else {
            bits.read(7)? + 11
        } as usize;
        if num < 18 {
            if i == 0 {
                return Err(damaged("bad Huffman table"));
            }
            let prev = table[i - 1];
            for _ in 0..n.min(table.len() - i) {
                table[i] = prev;
                i += 1;
            }
        } else {
            i += n.min(table.len() - i);
        }
    }
    let (literal, rest) = table.split_at(NC);
    let (distance, rest) = rest.split_at(DC);
    let (low_distance, repeat) = rest.split_at(LDC);
    Ok(Tables {
        literal: Table::new(literal)?,
        distance: Table::new(distance)?,
        low_distance: Table::new(low_distance)?,
        repeat: Table::new(repeat)?,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/rar")
            .join(name)
    }

    fn crc_of(archive: &str, name: &str) -> u32 {
        crc32fast::hash(&read(&sample(archive), name, u64::MAX).unwrap())
    }

    fn var(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    fn block(out: &mut Vec<u8>, body: &[u8]) {
        let mut sized = Vec::new();
        var(&mut sized, body.len() as u64);
        sized.extend_from_slice(body);
        out.extend_from_slice(&crc32fast::hash(&sized).to_le_bytes());
        out.extend_from_slice(&sized);
    }

    /// Writes a RAR 5 archive with the given files stored (not compressed), which is
    /// all that tests of code outside this module need.
    pub(crate) fn write_rar(path: &Path, files: &[(&str, &[u8])]) {
        let mut out = SIGNATURE.to_vec();
        block(&mut out, &[1, 0, 0]);
        for (name, data) in files {
            let mut h = vec![2, 2];
            var(&mut h, data.len() as u64);
            h.push(4); // file flags: CRC32 present
            var(&mut h, data.len() as u64);
            h.push(0x20); // attributes
            h.extend_from_slice(&crc32fast::hash(data).to_le_bytes());
            h.extend_from_slice(&[0, 1]); // stored, version 0; Unix host
            var(&mut h, name.len() as u64);
            h.extend_from_slice(name.as_bytes());
            block(&mut out, &h);
            out.extend_from_slice(data);
        }
        block(&mut out, &[5, 0, 0]);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn reads_compressed_and_solid_archives() {
        let names =
            |a: &str| -> Vec<String> { entries(&sample(a)).unwrap().into_iter().map(|e| e.name).collect() };
        assert_eq!(names("compressed.rar"), ["test.bin"]);
        // CRCs from libarchive's tests; read() also checks the CRC stored in the archive.
        assert_eq!(crc_of("win32.rar", "test.bin"), 0x7cca_70cd);
        assert_eq!(crc_of("win32.rar", "test3.bin"), 0x9fb1_23d9);
        assert_eq!(crc_of("arm.rar", "elf-Linux-ARMv7-ls"), 0x886f_91eb);
        assert_eq!(crc_of("blake2.rar", "cebula.txt"), 0x7e5e_c49e);
        // The last file of a solid archive needs every file before it.
        assert_eq!(names("solid.rar").len(), 7);
        assert_eq!(crc_of("solid.rar", "test6.bin"), 0x36a4_48ff);
        assert_eq!(crc_of("solid.rar", "test1.bin"), 0x7e13_b2c6);
        let data = read(&sample("compressed.rar"), "test.bin", u64::MAX).unwrap();
        assert_eq!(data.len(), 1200);
        assert!(read(&sample("compressed.rar"), "test.bin", 1000).is_err());
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let encrypted = entries(&sample("encrypted.rar")).unwrap();
        assert_eq!(encrypted.iter().filter(|e| e.readable()).count(), 2);
        let err = read(&sample("encrypted.rar"), "b.txt", u64::MAX).unwrap_err();
        assert_eq!(err.to_string(), "the archive is password-protected");
        assert_eq!(
            read(&sample("encrypted.rar"), "a.txt", u64::MAX).unwrap().len(),
            18
        );

        let links = entries(&sample("hardlink.rar")).unwrap();
        assert_eq!(
            links.iter().map(|e| e.readable()).collect::<Vec<_>>(),
            [true, false]
        );
        assert_eq!(
            read(&sample("hardlink.rar"), "gone.txt", u64::MAX)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );

        let dir = std::env::temp_dir().join(format!("omo-rar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rar4 = dir.join("old.rar");
        std::fs::write(&rar4, b"Rar!\x1a\x07\x00\xcf\x90\x73\x00\x00\x0d\x00").unwrap();
        assert_eq!(
            entries(&rar4).unwrap_err().to_string(),
            "RAR 4 archives are not supported"
        );
        // A damaged block must fail, never panic.
        let mut damaged = std::fs::read(sample("arm.rar")).unwrap();
        let mid = damaged.len() / 2;
        damaged[mid..mid + 64].fill(0x55);
        std::fs::write(dir.join("bad.rar"), &damaged).unwrap();
        assert!(read(&dir.join("bad.rar"), "elf-Linux-ARMv7-ls", u64::MAX).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn written_archives_read_back() {
        let dir = std::env::temp_dir().join(format!("omo-rar-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pack.rar");
        write_rar(
            &path,
            &[("parts/head.stl", b"solid head"), ("body.obj", b"v 0 0 0")],
        );
        let list = entries(&path).unwrap();
        assert_eq!(
            list.iter().map(|e| (e.name.as_str(), e.size)).collect::<Vec<_>>(),
            [("parts/head.stl", 10), ("body.obj", 7)]
        );
        assert_eq!(read(&path, "body.obj", u64::MAX).unwrap(), b"v 0 0 0");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
