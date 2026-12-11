//! Thumbnail cache on disk, keyed by content hash.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::render::{Image, RENDERER_VERSION};

pub const THUMB_SIZE: u32 = 256;
pub const SUPERSAMPLE: u32 = 2;

#[derive(Debug, Clone)]
pub struct ThumbCache {
    dir: PathBuf,
}

impl ThumbCache {
    /// Rendered and embedded thumbnails share a versioned directory, so a
    /// renderer change starts from an empty cache.
    pub fn new(base: &Path) -> io::Result<ThumbCache> {
        let dir = base.join(format!("v{RENDERER_VERSION}"));
        fs::create_dir_all(&dir)?;
        Ok(ThumbCache { dir })
    }

    /// `hash` is hex; files are sharded by their first two characters.
    pub fn path(&self, hash: &str) -> Option<PathBuf> {
        let valid = hash.len() >= 8 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        valid.then(|| self.dir.join(&hash[..2]).join(hash))
    }

    pub fn contains(&self, hash: &str) -> bool {
        self.path(hash).is_some_and(|p| p.is_file())
    }

    pub fn read(&self, hash: &str) -> Option<Vec<u8>> {
        fs::read(self.path(hash)?).ok()
    }

    /// Writes atomically: concurrent workers rendering the same content never
    /// expose a half-written file.
    pub fn write(&self, hash: &str, data: &[u8]) -> io::Result<()> {
        let path = self
            .path(hash)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid hash"))?;
        fs::create_dir_all(path.parent().expect("sharded path has a parent"))?;
        // Identical files are processed in parallel and write the same thumbnail: each
        // write needs its own temporary file, or one rename finds the other's gone.
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let n = WRITES.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("tmp{}-{n}", std::process::id()));
        fs::write(&tmp, data)?;
        fs::rename(&tmp, &path)
    }
}

pub fn encode_png(img: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("writing to a Vec cannot fail");
    writer
        .write_image_data(&img.pixels)
        .expect("pixel buffer matches the header");
    writer.finish().expect("writing to a Vec cannot fail");
    out
}

/// Content type of a cached thumbnail; embedded ones may be JPEG.
pub fn mime_type(data: &[u8]) -> &'static str {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else {
        "image/png"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trips() {
        let img = Image {
            width: 2,
            height: 1,
            pixels: vec![255, 0, 0, 255, 0, 0, 0, 0],
        };
        let data = encode_png(&img);
        let decoder = png::Decoder::new(io::Cursor::new(&data));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (2, 1));
        assert_eq!(&buf[..info.buffer_size()], &img.pixels[..]);
        assert_eq!(mime_type(&data), "image/png");
    }

    #[test]
    fn cache_rejects_path_traversal() {
        let dir = std::env::temp_dir().join(format!("omo-thumbs-{}", std::process::id()));
        let cache = ThumbCache::new(&dir).unwrap();
        assert!(cache.path("../../etc/passwd").is_none());
        assert!(cache.path("ab").is_none());
        cache.write("abcdef0123", b"data").unwrap();
        assert!(cache.contains("abcdef0123"));
        assert_eq!(cache.read("abcdef0123").as_deref(), Some(&b"data"[..]));
        fs::remove_dir_all(dir).unwrap();
    }
}
