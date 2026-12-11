//! Recursive discovery of mesh files under a root folder.

use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

use walkdir::WalkDir;

use crate::archive;
use crate::mesh::Format;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFile {
    /// '/'-separated path relative to the root.
    pub rel_path: String,
    pub format: Format,
    pub size: i64,
    pub mtime_ns: i64,
    /// Path inside the archive for a model in one; `rel_path` then ends with it.
    pub entry: Option<String>,
}

/// Lists every model file under `root`, and the models inside archives, skipping
/// hidden entries.
///
/// Fails only when the root itself is unreadable (e.g. an unplugged drive), so
/// callers never mistake an unavailable root for a root whose files were deleted.
/// Unreadable entries below the root are skipped.
pub fn walk(root: &Path) -> io::Result<Vec<FoundFile>> {
    if !std::fs::metadata(root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "root is not a directory",
        ));
    }
    let mut out = Vec::new();
    let entries = WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.is_hidden());
    for entry in entries.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let format = Format::from_path(entry.path());
        let is_archive = archive::is_archive(entry.path());
        if format.is_none() && !is_archive {
            continue;
        }
        // Paths we cannot represent as UTF-8 could not be reopened from the index.
        let Some(rel_path) = to_index_path(entry.relative_path()) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as i64);
        if let Some(format) = format {
            out.push(FoundFile {
                rel_path,
                format,
                size: meta.len() as i64,
                mtime_ns,
                entry: None,
            });
            continue;
        }
        // Models inside share the archive's time: any change to it rechecks them all.
        match archive::entries(entry.path()) {
            Ok(models) => out.extend(models.into_iter().map(|m| FoundFile {
                rel_path: format!("{rel_path}/{}", m.name),
                format: m.format,
                size: m.size as i64,
                mtime_ns,
                entry: Some(m.name),
            })),
            // Unreadable (e.g. still downloading): its models count as gone for now.
            Err(e) => eprintln!("cannot read archive {rel_path}: {e}"),
        }
    }
    Ok(out)
}

fn to_index_path(rel: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

/// Splits an index path into its directory ('' at the root) and file name.
pub fn split(rel_path: &str) -> (&str, &str) {
    rel_path.rsplit_once('/').unwrap_or(("", rel_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn finds_meshes_and_skips_hidden_and_other_files() {
        let root = std::env::temp_dir().join(format!("omo-walk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["a/b", ".hidden", "c"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for (path, data) in [
            ("top.stl", "x"),
            ("a/b/deep.3MF", "xyz"),
            ("a/notes.txt", ""),
            (".hidden/secret.stl", ""),
            ("c/.dot.stl", ""),
        ] {
            fs::write(root.join(path), data).unwrap();
        }

        crate::archive::tests::write_zip(
            &root.join("a/pack.zip"),
            &[("parts/head.stl", b"solid"), ("notes.txt", b"")],
        );
        fs::write(root.join("a/broken.zip"), "not a zip").unwrap();

        let mut found = walk(&root).unwrap();
        found.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        let summary: Vec<_> = found
            .iter()
            .map(|f| (f.rel_path.as_str(), f.format, f.size, f.entry.as_deref()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("a/b/deep.3MF", Format::ThreeMf, 3, None),
                (
                    "a/pack.zip/parts/head.stl",
                    Format::Stl,
                    5,
                    Some("parts/head.stl")
                ),
                ("top.stl", Format::Stl, 1, None),
            ]
        );
        assert!(found.iter().all(|f| f.mtime_ns > 0));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_root_is_an_error_not_an_empty_folder() {
        assert!(walk(Path::new("/definitely/not/here")).is_err());
    }

    #[test]
    fn split_paths() {
        assert_eq!(split("a/b/c.stl"), ("a/b", "c.stl"));
        assert_eq!(split("c.stl"), ("", "c.stl"));
    }
}
