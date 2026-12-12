//! Discovering files and turning each one into indexed metadata and a thumbnail.

pub mod diff;
pub mod indexer;
pub mod walk;

use std::path::PathBuf;

use crate::archive;
use crate::db::{MeshMeta, ThumbKind};
use crate::mesh::{Bounds, Format, MeshError, TriangleSource, blend, ctp, obj, stl, threemf};
use crate::render::render;
use crate::thumbs::{SUPERSAMPLE, THUMB_SIZE, ThumbCache, encode_png};

/// A file to hash, parse and thumbnail. `size` and `mtime_ns` are what the
/// scan saw; results are discarded if the file has changed since.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub file_id: i64,
    /// The file on disk: the model itself, or the archive it is in.
    pub path: PathBuf,
    /// Path inside the archive for a model in one.
    pub entry: Option<String>,
    pub format: Format,
    pub size: i64,
    pub mtime_ns: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobResult {
    pub file_id: i64,
    pub size: i64,
    pub mtime_ns: i64,
    pub hash: Option<[u8; 32]>,
    pub outcome: Result<MeshMeta, String>,
}

/// Runs one job. `known` looks up content that was already processed, so moved
/// or duplicated files cost a hash instead of a parse and a render.
pub fn process(job: &Job, known: impl Fn(&[u8; 32]) -> Option<MeshMeta>, thumbs: &ThumbCache) -> JobResult {
    let mut result = JobResult {
        file_id: job.file_id,
        size: job.size,
        mtime_ns: job.mtime_ns,
        hash: None,
        outcome: Err(String::new()),
    };
    // Read rather than mmap: a file truncated by another program while mapped
    // would crash the whole app with SIGBUS.
    let data = match archive::read(&job.path, job.entry.as_deref()) {
        Ok(d) => d,
        Err(e) => {
            result.outcome = Err(format!("cannot read file: {e}"));
            return result;
        }
    };
    let hash = blake3::hash(&data);
    let hex = hash.to_hex();
    result.hash = Some(*hash.as_bytes());

    if let Some(meta) = known(hash.as_bytes())
        && (meta.thumb == ThumbKind::Failed || thumbs.contains(&hex))
    {
        result.outcome = Ok(meta);
        return result;
    }
    result.outcome = analyze(job.format, &data, &hex, thumbs).map_err(|e| e.to_string());
    result
}

/// Parses `data`, measures it and writes its thumbnail under `hash`.
pub fn analyze(format: Format, data: &[u8], hash: &str, thumbs: &ThumbCache) -> Result<MeshMeta, MeshError> {
    match format {
        Format::Stl => {
            let stl = stl::parse(data)?;
            Ok(describe(stl.as_source(), None, hash, thumbs))
        }
        Format::ThreeMf => {
            let parsed = threemf::parse(data)?;
            Ok(describe(&parsed.mesh, parsed.thumbnail.as_deref(), hash, thumbs))
        }
        Format::Obj => Ok(describe(&obj::parse(data)?, None, hash, thumbs)),
        Format::Blend => Ok(describe(&blend::parse(data)?, None, hash, thumbs)),
        Format::Ctp => {
            // ChiTuBox's own preview shows the plate with supports, as the user saw it.
            let preview = ctp::preview(data, THUMB_SIZE).map(|image| encode_png(&image));
            Ok(describe(&ctp::parse(data)?, preview.as_deref(), hash, thumbs))
        }
    }
}

fn describe(src: &dyn TriangleSource, embedded: Option<&[u8]>, hash: &str, thumbs: &ThumbCache) -> MeshMeta {
    let bounds = Bounds::of(src);
    let written = match embedded {
        Some(image) => thumbs.write(hash, image).map(|_| ThumbKind::Embedded),
        None => {
            let image = render(src, &bounds, THUMB_SIZE, SUPERSAMPLE);
            thumbs
                .write(hash, &encode_png(&image))
                .map(|_| ThumbKind::Rendered)
        }
    };
    MeshMeta {
        triangles: src.triangle_count() as i64,
        size: bounds.size(),
        thumb: written.unwrap_or(ThumbKind::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("omo-process-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const STL: &str = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 4 0 0\nvertex 0 2 1\nendloop\nendfacet\nendsolid t\n";

    fn job(path: PathBuf) -> Job {
        Job {
            file_id: 1,
            path,
            format: Format::Stl,
            size: STL.len() as i64,
            mtime_ns: 1,
            entry: None,
        }
    }

    #[test]
    fn processes_a_file_and_skips_known_content() {
        let dir = temp("ok");
        let thumbs = ThumbCache::new(&dir.join("thumbs")).unwrap();
        let path = dir.join("tri.stl");
        fs::write(&path, STL).unwrap();

        let r = process(&job(path.clone()), |_| None, &thumbs);
        let meta = r.outcome.clone().unwrap();
        assert_eq!(
            (meta.triangles, meta.size, meta.thumb),
            (1, [4.0, 2.0, 1.0], ThumbKind::Rendered)
        );
        let hex = blake3::Hash::from(r.hash.unwrap()).to_hex();
        assert!(thumbs.read(&hex).unwrap().starts_with(b"\x89PNG"));

        // Same content again: no parse, the cached metadata is reused.
        let looked_up = Cell::new(false);
        let again = process(
            &job(path),
            |h| {
                looked_up.set(true);
                assert_eq!(h, &r.hash.unwrap());
                Some(MeshMeta {
                    triangles: 99,
                    ..meta.clone()
                })
            },
            &thumbs,
        );
        assert!(looked_up.get());
        assert_eq!(again.outcome.unwrap().triangles, 99);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn processes_a_model_inside_an_archive() {
        let dir = temp("zip");
        let thumbs = ThumbCache::new(&dir.join("thumbs")).unwrap();
        let path = dir.join("pack.zip");
        archive::tests::write_zip(&path, &[("parts/tri.stl", STL.as_bytes())]);
        let r = process(
            &Job {
                entry: Some("parts/tri.stl".into()),
                ..job(path.clone())
            },
            |_| None,
            &thumbs,
        );
        assert_eq!(r.outcome.unwrap().triangles, 1);
        // Same content as the file on its own: copies are found across archives.
        assert_eq!(r.hash.unwrap(), *blake3::hash(STL.as_bytes()).as_bytes());

        let missing = process(
            &Job {
                entry: Some("parts/gone.stl".into()),
                ..job(path)
            },
            |_| None,
            &thumbs,
        );
        assert!(missing.outcome.unwrap_err().starts_with("cannot read file"));

        for name in ["pack.7z", "pack.rar"] {
            let path = dir.join(name);
            if name.ends_with("7z") {
                archive::tests::write_7z(&path, &[("parts/tri.stl", STL.as_bytes())]);
            } else {
                archive::tests::write_rar(&path, &[("parts/tri.stl", STL.as_bytes())]);
            }
            let r = process(
                &Job {
                    entry: Some("parts/tri.stl".into()),
                    ..job(path)
                },
                |_| None,
                &thumbs,
            );
            assert_eq!(r.hash.unwrap(), *blake3::hash(STL.as_bytes()).as_bytes());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reports_unreadable_and_invalid_files() {
        let dir = temp("bad");
        let thumbs = ThumbCache::new(&dir.join("thumbs")).unwrap();
        let r = process(&job(dir.join("nope.stl")), |_| None, &thumbs);
        assert!(r.hash.is_none());
        assert!(r.outcome.unwrap_err().starts_with("cannot read file"));

        let path = dir.join("junk.stl");
        fs::write(&path, b"junk").unwrap();
        let r = process(&job(path), |_| None, &thumbs);
        assert!(
            r.hash.is_some(),
            "the hash is kept so a broken file can still be matched"
        );
        assert_eq!(r.outcome.unwrap_err(), "file is truncated");
        fs::remove_dir_all(dir).unwrap();
    }
}
