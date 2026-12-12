//! Guide images for groups and models, chosen by the user. They are copied into the app's own
//! data directory, named by content hash, so the original file is never touched and
//! moving or deleting it later does not lose the picture.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Larger files are almost certainly not reference pictures.
pub const MAX_BYTES: u64 = 30 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ImageStore {
    dir: PathBuf,
}

impl ImageStore {
    pub fn new(dir: &Path) -> io::Result<ImageStore> {
        fs::create_dir_all(dir)?;
        Ok(ImageStore {
            dir: dir.to_path_buf(),
        })
    }

    /// Copies an image in and returns its stored name. Errors are messages meant for
    /// the user.
    pub fn import(&self, source: &Path) -> Result<String, String> {
        let size = fs::metadata(source)
            .map_err(|e| format!("cannot read the image: {e}"))?
            .len();
        if size > MAX_BYTES {
            return Err(format!(
                "the image is larger than {} MB",
                MAX_BYTES / (1024 * 1024)
            ));
        }
        let data = fs::read(source).map_err(|e| format!("cannot read the image: {e}"))?;
        let ext = kind(&data).ok_or("not a PNG, JPEG, WebP or GIF image")?;
        let name = format!("{}.{ext}", blake3::hash(&data).to_hex());
        let path = self.dir.join(&name);
        if !path.is_file() {
            let tmp = self.dir.join(format!("{name}.tmp{}", std::process::id()));
            fs::write(&tmp, &data)
                .and_then(|_| fs::rename(&tmp, &path))
                .map_err(|e| format!("cannot store the image: {e}"))?;
        }
        Ok(name)
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        valid_name(name).then(|| fs::read(self.dir.join(name)).ok())?
    }

    /// Deletes stored images no group or model uses any more.
    pub fn sweep(&self, in_use: &HashSet<String>) -> io::Result<()> {
        for entry in fs::read_dir(&self.dir)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !in_use.contains(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

/// Extension for a supported image, from its first bytes.
fn kind(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("webp")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("gif")
    } else {
        None
    }
}

pub fn mime_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, ext)| ext) {
        Some("jpg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "image/png",
    }
}

/// Only names this store creates: a hex hash and a known extension.
fn valid_name(name: &str) -> bool {
    name.split_once('.').is_some_and(|(hash, ext)| {
        hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(ext, "png" | "jpg" | "webp" | "gif")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("omo-images-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn imports_by_content_and_sweeps_unused() {
        let dir = temp_dir("import");
        let store = ImageStore::new(&dir.join("images")).unwrap();
        let source = dir.join("guide.jpeg");
        fs::write(&source, [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]).unwrap();

        let name = store.import(&source).unwrap();
        assert!(name.ends_with(".jpg"));
        assert_eq!(store.import(&source).unwrap(), name, "same content, same name");
        assert_eq!(store.read(&name).unwrap().len(), 7);
        assert!(source.exists(), "the original is left alone");

        store.sweep(&HashSet::from([name.clone()])).unwrap();
        assert!(store.read(&name).is_some());
        store.sweep(&HashSet::new()).unwrap();
        assert!(store.read(&name).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_other_files_and_names() {
        let dir = temp_dir("reject");
        let store = ImageStore::new(&dir.join("images")).unwrap();
        let source = dir.join("notes.txt");
        fs::write(&source, "hello").unwrap();
        assert!(store.import(&source).is_err());
        assert!(store.read("../index.sqlite").is_none());
        assert!(store.read("abc.png").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_image_kinds() {
        assert_eq!(kind(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(kind(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(kind(b"GIF89a.."), Some("gif"));
        assert_eq!(kind(b"<svg>"), None);
    }
}
