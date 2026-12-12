//! Models inside `.zip`, `.7z` and `.rar` archives, listed and read in place: nothing is
//! extracted to disk. An archive is indexed like a folder, so a model inside `pack.zip`
//! gets the index path `pack.zip/inner/model.stl`, and its row keeps the part after the
//! archive (`inner/model.stl`) as its entry.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

use sevenz_rust2::{ArchiveReader, Password};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::mesh::Format;

mod rar;

/// Entries this large are not models; reading one would exhaust memory.
const MAX_ENTRY: u64 = 4 << 30;
/// Bounds the listing of archives with absurd numbers of entries.
const MAX_ENTRIES: usize = 100_000;

/// A model inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// '/'-separated path inside the archive.
    pub name: String,
    pub format: Format,
    /// Uncompressed size in bytes.
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Zip,
    SevenZip,
    Rar,
}

fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?;
    if ext.eq_ignore_ascii_case("zip") {
        Some(Kind::Zip)
    } else if ext.eq_ignore_ascii_case("7z") {
        Some(Kind::SevenZip)
    } else if ext.eq_ignore_ascii_case("rar") {
        Some(Kind::Rar)
    } else {
        None
    }
}

pub fn is_archive(path: &Path) -> bool {
    kind(path).is_some()
}

/// The models inside an archive, skipping hidden entries and macOS metadata. Only
/// the archive's directory is read, not the compressed data.
pub fn entries(path: &Path) -> io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    let mut push = |name: &str, size: u64| {
        if !usable(name) {
            return;
        }
        if let Some(format) = Format::from_path(Path::new(name)) {
            out.push(Entry {
                name: name.to_owned(),
                format,
                size,
            });
        }
    };
    match kind(path) {
        Some(Kind::SevenZip) => {
            let archive = open_7z(path)?;
            for file in archive.archive().files.iter().take(MAX_ENTRIES) {
                if file.has_stream() && !file.is_directory() && !file.is_anti_item() {
                    push(&seven_zip_name(file.name()), file.size());
                }
            }
        }
        Some(Kind::Rar) => {
            // Links and files split across volumes are left out; encrypted files are
            // listed so they show why they cannot be read.
            for file in rar::entries(path)?.iter().take(MAX_ENTRIES) {
                if file.has_data() {
                    push(&file.name, file.size);
                }
            }
        }
        _ => {
            let mut zip = open_zip(path)?;
            for i in 0..zip.len().min(MAX_ENTRIES) {
                let Ok(file) = zip.by_index_raw(i) else {
                    continue;
                };
                // Names that are not valid text could not be stored and found again.
                let Ok(name) = file.name() else {
                    continue;
                };
                if !file.is_dir() {
                    push(&name, file.size());
                }
            }
        }
    }
    Ok(out)
}

/// The bytes of a file on disk, or of `entry` inside the archive at `path`.
pub fn read(path: &Path, entry: Option<&str>) -> io::Result<Vec<u8>> {
    let Some(entry) = entry else {
        return std::fs::read(path);
    };
    match kind(path) {
        Some(Kind::SevenZip) => read_7z(path, entry),
        Some(Kind::Rar) => rar::read(path, entry, MAX_ENTRY),
        _ => read_zip(path, entry),
    }
}

fn read_zip(path: &Path, entry: &str) -> io::Result<Vec<u8>> {
    let mut zip = open_zip(path)?;
    let file = zip.by_name(entry).map_err(zip_error)?;
    let size = checked_size(file.size())?;
    let mut data = Vec::with_capacity(size as usize);
    // The size comes from the archive itself: never read more than it promised.
    file.take(size + 1)
        .read_to_end(&mut data)
        .map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => io::Error::other(format!("the archive is damaged: {e}")),
            _ => e,
        })?;
    if data.len() as u64 != size {
        return Err(io::Error::other("the archive is damaged: wrong file size"));
    }
    Ok(data)
}

/// In a solid archive (the 7-Zip default) every file before `entry` in its block is
/// decompressed and thrown away, so later entries take longer to read.
fn read_7z(path: &Path, entry: &str) -> io::Result<Vec<u8>> {
    let mut archive = open_7z(path)?;
    // Names are found by their normalized form; the archive may store backslashes.
    let Some(file) = archive
        .archive()
        .files
        .iter()
        .find(|f| f.has_stream() && seven_zip_name(f.name()) == entry)
    else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "not found in the archive",
        ));
    };
    checked_size(file.size())?;
    let name = file.name().to_owned();
    // The reader checks the size and CRC the archive declares.
    archive.read_file(&name).map_err(seven_zip_error)
}

fn checked_size(size: u64) -> io::Result<u64> {
    if size > MAX_ENTRY {
        return Err(io::Error::other("the file inside the archive is too large"));
    }
    Ok(size)
}

fn open_zip(path: &Path) -> io::Result<ZipArchive<BufReader<File>>> {
    ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_error)
}

fn open_7z(path: &Path) -> io::Result<ArchiveReader<File>> {
    let mut archive = ArchiveReader::new(File::open(path)?, Password::empty()).map_err(seven_zip_error)?;
    // Models are already processed in parallel; one decoder thread each is enough.
    archive.set_thread_count(1);
    Ok(archive)
}

/// 7z names may hold backslashes (archives made by some Windows tools); they are
/// indexed with '/'.
fn seven_zip_name(name: &str) -> String {
    name.replace('\\', "/")
}

/// Entry names that can be indexed and found again: plain relative paths, no hidden
/// parts. Names written with backslashes or `..` are skipped rather than guessed at.
fn usable(name: &str) -> bool {
    !name.starts_with('/')
        && !name.contains('\\')
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && part != "__MACOSX")
}

fn zip_error(e: ZipError) -> io::Error {
    match e {
        ZipError::Io(e) => e,
        ZipError::FileNotFound => io::Error::new(io::ErrorKind::NotFound, "not found in the archive"),
        ZipError::UnsupportedArchive(msg) if msg.contains("assword") => {
            io::Error::other("the archive is password-protected")
        }
        e => io::Error::other(format!("cannot read the archive: {e}")),
    }
}

fn seven_zip_error(e: sevenz_rust2::Error) -> io::Error {
    use sevenz_rust2::Error;
    match e {
        Error::Io(e, _) | Error::FileOpen(e, _) => e,
        Error::FileNotFound => io::Error::new(io::ErrorKind::NotFound, "not found in the archive"),
        Error::PasswordRequired | Error::MaybeBadPassword(_) => {
            io::Error::other("the archive is password-protected")
        }
        // Built without AES support: encrypted archives fail on the unknown method.
        Error::UnsupportedCompressionMethod(m) if m.starts_with("AES") => {
            io::Error::other("the archive is password-protected")
        }
        e => io::Error::other(format!("cannot read the archive: {e}")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    /// Writes a zip with the given files.
    pub(crate) fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, data) in files {
            if name.ends_with('/') {
                zip.add_directory(*name, SimpleFileOptions::default()).unwrap();
            } else {
                zip.start_file(*name, SimpleFileOptions::default()).unwrap();
                zip.write_all(data).unwrap();
            }
        }
        zip.finish().unwrap();
    }

    pub(crate) use super::rar::tests::write_rar;

    /// Writes a solid 7z with the given files.
    pub(crate) fn write_7z(path: &Path, files: &[(&str, &[u8])]) {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
        let mut writer = ArchiveWriter::create(path).unwrap();
        let entries = files
            .iter()
            .map(|(name, _)| ArchiveEntry::new_file(name))
            .collect();
        let readers = files.iter().map(|(_, data)| SourceReader::new(*data)).collect();
        writer.push_archive_entries(entries, readers).unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn lists_and_reads_models_inside() {
        let dir = std::env::temp_dir().join(format!("omo-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Pack.ZIP");
        write_zip(
            &path,
            &[
                ("parts/", b""),
                ("parts/head.stl", b"solid head"),
                ("parts/body.OBJ", b"v 0 0 0"),
                ("readme.txt", b"hi"),
                ("__MACOSX/parts/._head.stl", b"meta"),
                ("parts/.hidden.stl", b"x"),
            ],
        );
        assert!(is_archive(&path));
        let mut found = entries(&path).unwrap();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(
            found,
            [
                Entry {
                    name: "parts/body.OBJ".into(),
                    format: Format::Obj,
                    size: 7
                },
                Entry {
                    name: "parts/head.stl".into(),
                    format: Format::Stl,
                    size: 10
                },
            ]
        );
        assert_eq!(read(&path, Some("parts/head.stl")).unwrap(), b"solid head");
        assert_eq!(
            read(&path, Some("parts/gone.stl")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(read(&path, None).unwrap(), std::fs::read(&path).unwrap());

        std::fs::write(dir.join("broken.zip"), b"not a zip").unwrap();
        assert!(entries(&dir.join("broken.zip")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lists_and_reads_models_inside_7z() {
        let dir = std::env::temp_dir().join(format!("omo-archive-7z-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Pack.7Z");
        write_7z(
            &path,
            &[
                ("parts/head.stl", b"solid head"),
                ("parts\\body.OBJ", b"v 0 0 0"),
                ("readme.txt", b"hi"),
                ("parts/.hidden.stl", b"x"),
            ],
        );
        assert!(is_archive(&path));
        let mut found = entries(&path).unwrap();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let names: Vec<_> = found.iter().map(|e| (e.name.as_str(), e.size)).collect();
        assert_eq!(names, [("parts/body.OBJ", 7), ("parts/head.stl", 10)]);
        // The second entry of a solid block, stored with a backslash.
        assert_eq!(read(&path, Some("parts/body.OBJ")).unwrap(), b"v 0 0 0");
        assert_eq!(read(&path, Some("parts/head.stl")).unwrap(), b"solid head");
        assert_eq!(
            read(&path, Some("parts/gone.stl")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );

        std::fs::write(dir.join("broken.7z"), b"not a 7z").unwrap();
        assert!(entries(&dir.join("broken.7z")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lists_and_reads_models_inside_rar() {
        let dir = std::env::temp_dir().join(format!("omo-archive-rar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Pack.RAR");
        write_rar(
            &path,
            &[
                ("parts/head.stl", b"solid head"),
                ("readme.txt", b"hi"),
                ("__MACOSX/x.stl", b"m"),
            ],
        );
        assert!(is_archive(&path));
        let found = entries(&path).unwrap();
        assert_eq!(
            found.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["parts/head.stl"]
        );
        assert_eq!(read(&path, Some("parts/head.stl")).unwrap(), b"solid head");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_names_that_cannot_be_found_again() {
        assert!(usable("a/b.stl"));
        for name in ["/abs.stl", "a\\b.stl", "../up.stl", "a//b.stl", ".hidden/x.stl"] {
            assert!(!usable(name), "{name}");
        }
    }
}
