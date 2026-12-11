//! The app's only persistent state besides the thumbnail cache.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::mesh::Format;
use crate::render::RENDERER_VERSION;
use crate::scan::diff::{Diff, Known};
use crate::scan::walk::split;
use crate::scan::{Job, JobResult};

pub use rusqlite::Error;
pub type Result<T> = rusqlite::Result<T>;

const SCHEMA: &str = include_str!("schema.sql");
const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pending = 0,
    Ok = 1,
    Error = 2,
    Missing = 3,
}

impl Status {
    fn from_i64(v: i64) -> Status {
        match v {
            1 => Status::Ok,
            2 => Status::Error,
            3 => Status::Missing,
            _ => Status::Pending,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbKind {
    Rendered = 1,
    Embedded = 2,
    Failed = 3,
}

impl ThumbKind {
    fn from_i64(v: i64) -> ThumbKind {
        match v {
            1 => ThumbKind::Rendered,
            2 => ThumbKind::Embedded,
            _ => ThumbKind::Failed,
        }
    }
}

/// Facts derived from a file's content.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshMeta {
    pub triangles: i64,
    /// Bounding box size in millimetres.
    pub size: [f32; 3],
    pub thumb: ThumbKind,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    pub id: i64,
    pub path: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelQuery {
    pub root_id: Option<i64>,
    /// Folder relative to the root; includes subfolders.
    pub dir: Option<String>,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSummary {
    pub id: i64,
    pub root_id: i64,
    pub name: String,
    pub rel_path: String,
    pub format: &'static str,
    pub size: i64,
    pub hash: Option<String>,
    pub status: &'static str,
    pub error: Option<String>,
    pub triangles: Option<i64>,
    /// Bounding box size in millimetres.
    pub dims: Option<[f64; 3]>,
    pub has_thumb: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPage {
    pub total: i64,
    pub items: Vec<ModelSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderNode {
    pub name: String,
    /// Relative to the root, '' for the root itself.
    pub path: String,
    /// Files in this folder and all its subfolders.
    pub count: i64,
    pub children: Vec<FolderNode>,
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        let conn = Connection::open(path)?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Db::init(conn)
    }

    pub fn open_in_memory() -> Result<Db> {
        Db::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Db> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            0 => {
                conn.execute_batch(SCHEMA)?;
                conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            SCHEMA_VERSION => {}
            v => {
                return Err(Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISMATCH),
                    Some(format!("index was created by a newer version (schema {v})")),
                ));
            }
        }
        Ok(Db { conn })
    }

    // Roots

    pub fn add_root(&self, path: &str) -> Result<Root> {
        self.conn.execute(
            "INSERT OR IGNORE INTO roots (path, added_at) VALUES (?1, ?2)",
            params![path, now()],
        )?;
        self.conn
            .query_row("SELECT id, path FROM roots WHERE path = ?1", [path], |r| {
                Ok(Root {
                    id: r.get(0)?,
                    path: r.get(1)?,
                })
            })
    }

    pub fn roots(&self) -> Result<Vec<Root>> {
        let mut stmt = self.conn.prepare("SELECT id, path FROM roots ORDER BY path")?;
        stmt.query_map([], |r| {
            Ok(Root {
                id: r.get(0)?,
                path: r.get(1)?,
            })
        })?
        .collect()
    }

    pub fn root(&self, id: i64) -> Result<Option<Root>> {
        self.conn
            .query_row("SELECT id, path FROM roots WHERE id = ?1", [id], |r| {
                Ok(Root {
                    id: r.get(0)?,
                    path: r.get(1)?,
                })
            })
            .optional()
    }

    /// Forgets a root and everything indexed under it, tags included.
    pub fn remove_root(&mut self, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM search WHERE rowid IN (SELECT id FROM files WHERE root_id = ?1)",
            [id],
        )?;
        tx.execute("DELETE FROM roots WHERE id = ?1", [id])?;
        tx.commit()
    }

    // Indexing

    pub fn known_files(&self, root_id: i64) -> Result<HashMap<String, Known>> {
        let mut stmt = self
            .conn
            .prepare("SELECT rel_path, id, size, mtime_ns, status FROM files WHERE root_id = ?1")?;
        stmt.query_map([root_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Known {
                    id: r.get(1)?,
                    size: r.get(2)?,
                    mtime_ns: r.get(3)?,
                    status: Status::from_i64(r.get(4)?),
                },
            ))
        })?
        .collect()
    }

    /// Records a scan of `root` and returns the files that need processing.
    pub fn apply_scan(&mut self, root: &Root, diff: &Diff) -> Result<Vec<Job>> {
        let tx = self.conn.transaction()?;
        let mut jobs = Vec::with_capacity(diff.new.len() + diff.changed.len());
        let base = PathBuf::from(&root.path);
        let job = |id: i64, f: &crate::scan::walk::FoundFile| Job {
            file_id: id,
            path: base.join(&f.rel_path),
            format: f.format,
            size: f.size,
            mtime_ns: f.mtime_ns,
        };

        for f in &diff.new {
            let (dir, name) = split(&f.rel_path);
            tx.execute(
                "INSERT INTO files (root_id, rel_path, dir, name, format, size, mtime_ns, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                params![
                    root.id,
                    f.rel_path,
                    dir,
                    name,
                    f.format as i64,
                    f.size,
                    f.mtime_ns
                ],
            )?;
            let id = tx.last_insert_rowid();
            index_search(&tx, id)?;
            jobs.push(job(id, f));
        }

        for (id, f) in &diff.changed {
            tx.execute(
                "UPDATE files SET format = ?2, size = ?3, mtime_ns = ?4, status = 0,
                        error = NULL, missing_since = NULL
                 WHERE id = ?1",
                params![id, f.format as i64, f.size, f.mtime_ns],
            )?;
            index_search(&tx, *id)?;
            jobs.push(job(*id, f));
        }

        let ts = now();
        for id in &diff.missing {
            tx.execute(
                "UPDATE files SET status = 3, missing_since = ?2 WHERE id = ?1",
                params![id, ts],
            )?;
            tx.execute("DELETE FROM search WHERE rowid = ?1", [id])?;
            // The content may already be indexed elsewhere (moved to another
            // root, or a copy): hand this row's tags to it.
            let twin: Option<i64> = tx
                .query_row(
                    "SELECT p.id FROM files m JOIN files p ON p.hash = m.hash
                     WHERE m.id = ?1 AND p.id != m.id AND p.status IN (1, 2)
                       AND EXISTS (SELECT 1 FROM file_tags WHERE file_id = m.id)
                       AND NOT EXISTS (SELECT 1 FROM file_tags WHERE file_id = p.id)
                     LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(twin) = twin {
                merge_into(&tx, *id, twin)?;
            }
        }

        tx.commit()?;
        Ok(jobs)
    }

    /// Metadata for already-processed content, if it is current.
    pub fn mesh_meta(&self, hash: &[u8; 32]) -> Result<Option<MeshMeta>> {
        self.conn
            .query_row(
                "SELECT triangles, size_x, size_y, size_z, thumb FROM meshes
                 WHERE hash = ?1 AND thumb_ver = ?2",
                params![&hash[..], RENDERER_VERSION],
                |r| {
                    Ok(MeshMeta {
                        triangles: r.get(0)?,
                        size: [r.get(1)?, r.get(2)?, r.get(3)?],
                        thumb: ThumbKind::from_i64(r.get(4)?),
                    })
                },
            )
            .optional()
    }

    /// Stores processing results. Results for files that changed again while
    /// being processed are dropped; a newer job is already queued for them.
    pub fn apply_results(&mut self, results: &[JobResult]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for r in results {
            let hash = r.hash.as_ref().map(|h| &h[..]);
            let updated = match &r.outcome {
                Ok(meta) => {
                    tx.execute(
                        "INSERT OR REPLACE INTO meshes
                           (hash, triangles, size_x, size_y, size_z, thumb, thumb_ver)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            hash,
                            meta.triangles,
                            meta.size[0],
                            meta.size[1],
                            meta.size[2],
                            meta.thumb as i64,
                            RENDERER_VERSION
                        ],
                    )?;
                    tx.execute(
                        "UPDATE files SET hash = ?2, status = 1, error = NULL
                         WHERE id = ?1 AND size = ?3 AND mtime_ns = ?4 AND status = 0",
                        params![r.file_id, hash, r.size, r.mtime_ns],
                    )?
                }
                Err(msg) => tx.execute(
                    "UPDATE files SET hash = ?2, status = 2, error = ?5
                     WHERE id = ?1 AND size = ?3 AND mtime_ns = ?4 AND status = 0",
                    params![r.file_id, hash, r.size, r.mtime_ns, msg],
                )?,
            };
            if updated == 0 || hash.is_none() {
                continue;
            }
            // A new file whose content matches a missing one is that file,
            // moved or renamed outside the app: keep the old row and its tags.
            let moved_from: Option<i64> = tx
                .query_row(
                    "SELECT id FROM files
                     WHERE hash = ?1 AND status = 3 AND id != ?2
                       AND NOT EXISTS (SELECT 1 FROM file_tags WHERE file_id = ?2)
                     ORDER BY missing_since DESC LIMIT 1",
                    params![hash, r.file_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(old) = moved_from {
                merge_into(&tx, old, r.file_id)?;
            }
        }
        tx.commit()
    }

    /// Marks files whose thumbnails predate the current renderer as pending,
    /// so the next scan reprocesses them.
    pub fn requeue_stale(&self) -> Result<usize> {
        self.conn.execute(
            "UPDATE files SET status = 0
             WHERE status = 1 AND NOT EXISTS (
               SELECT 1 FROM meshes m WHERE m.hash = files.hash AND m.thumb_ver = ?1)",
            [RENDERER_VERSION],
        )
    }

    /// Drops rows missing for longer than `max_age_secs` and orphaned content.
    pub fn purge_missing(&self, max_age_secs: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM files WHERE status = 3 AND missing_since < ?1",
            [now() - max_age_secs],
        )?;
        self.conn.execute(
            "DELETE FROM meshes WHERE hash NOT IN (SELECT hash FROM files WHERE hash IS NOT NULL)",
            [],
        )?;
        Ok(())
    }

    // Queries

    pub fn query_models(&self, q: &ModelQuery) -> Result<ModelPage> {
        let dir = q.dir.as_deref().filter(|d| !d.is_empty());
        const FILTER: &str = "f.status != 3
            AND (?1 IS NULL OR f.root_id = ?1)
            AND (?2 IS NULL OR f.dir = ?2 OR substr(f.dir, 1, length(?2) + 1) = ?2 || '/')";

        let total = self.conn.query_row(
            &format!("SELECT count(*) FROM files f WHERE {FILTER}"),
            params![q.root_id, dir],
            |r| r.get(0),
        )?;

        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT f.id, f.root_id, f.name, f.rel_path, f.format, f.size, lower(hex(f.hash)),
                    f.status, f.error, m.triangles, m.size_x, m.size_y, m.size_z, m.thumb
             FROM files f LEFT JOIN meshes m ON m.hash = f.hash
             WHERE {FILTER}
             ORDER BY f.name COLLATE NOCASE, f.id
             LIMIT ?3 OFFSET ?4"
        ))?;
        let items = stmt
            .query_map(
                params![q.root_id, dir, q.limit.clamp(0, 1000), q.offset.max(0)],
                |r| {
                    let triangles: Option<i64> = r.get(9)?;
                    let thumb: Option<i64> = r.get(13)?;
                    Ok(ModelSummary {
                        id: r.get(0)?,
                        root_id: r.get(1)?,
                        name: r.get(2)?,
                        rel_path: r.get(3)?,
                        format: match Format::from_i64(r.get(4)?) {
                            Some(Format::ThreeMf) => "3mf",
                            _ => "stl",
                        },
                        size: r.get(5)?,
                        hash: r.get::<_, Option<String>>(6)?.filter(|h| !h.is_empty()),
                        status: match Status::from_i64(r.get(7)?) {
                            Status::Ok => "ok",
                            Status::Error => "error",
                            _ => "pending",
                        },
                        error: r.get(8)?,
                        triangles,
                        dims: match triangles {
                            Some(_) => Some([r.get(10)?, r.get(11)?, r.get(12)?]),
                            None => None,
                        },
                        has_thumb: matches!(thumb, Some(1 | 2)),
                    })
                },
            )?
            .collect::<Result<Vec<_>>>()?;
        Ok(ModelPage { total, items })
    }

    pub fn folder_tree(&self, root_id: i64) -> Result<FolderNode> {
        let mut stmt = self
            .conn
            .prepare("SELECT dir, count(*) FROM files WHERE root_id = ?1 AND status != 3 GROUP BY dir")?;
        let counts: Vec<(String, i64)> = stmt
            .query_map([root_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        Ok(build_tree(&counts))
    }

    /// Absolute path and format of a file that is currently on disk.
    pub fn file_location(&self, id: i64) -> Result<Option<(PathBuf, Format)>> {
        self.conn
            .query_row(
                "SELECT r.path, f.rel_path, f.format FROM files f JOIN roots r ON r.id = f.root_id
                 WHERE f.id = ?1 AND f.status != 3",
                [id],
                |r| {
                    let path = PathBuf::from(r.get::<_, String>(0)?).join(r.get::<_, String>(1)?);
                    Ok((path, r.get::<_, i64>(2)?))
                },
            )
            .optional()
            .map(|row| row.and_then(|(path, format)| Some((path, Format::from_i64(format)?))))
    }
}

/// Moves the location of row `from` onto row `keep` and deletes `from`.
/// `keep` retains its id, so its tags survive.
fn merge_into(tx: &Transaction, keep: i64, from: i64) -> Result<()> {
    type Location = (
        i64,
        String,
        String,
        String,
        i64,
        i64,
        i64,
        Option<Vec<u8>>,
        i64,
        Option<String>,
    );
    let loc: Location = tx.query_row(
        "SELECT root_id, rel_path, dir, name, format, size, mtime_ns, hash, status, error
         FROM files WHERE id = ?1",
        [from],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        },
    )?;
    tx.execute("DELETE FROM search WHERE rowid = ?1", [from])?;
    tx.execute("DELETE FROM files WHERE id = ?1", [from])?;
    tx.execute(
        "UPDATE files SET root_id = ?2, rel_path = ?3, dir = ?4, name = ?5, format = ?6,
                size = ?7, mtime_ns = ?8, hash = ?9, status = ?10, error = ?11,
                missing_since = NULL
         WHERE id = ?1",
        params![
            keep, loc.0, loc.1, loc.2, loc.3, loc.4, loc.5, loc.6, loc.7, loc.8, loc.9
        ],
    )?;
    index_search(tx, keep)
}

/// (Re)writes the full-text row of a file from its current name, folder and tags.
fn index_search(tx: &Transaction, id: i64) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO search (rowid, name, dir, tags)
         SELECT f.id, f.name, f.dir,
                coalesce((SELECT group_concat(t.name, ' ') FROM file_tags ft
                          JOIN tags t ON t.id = ft.tag_id WHERE ft.file_id = f.id), '')
         FROM files f WHERE f.id = ?1",
        [id],
    )?;
    Ok(())
}

fn build_tree(counts: &[(String, i64)]) -> FolderNode {
    #[derive(Default)]
    struct Node {
        own: i64,
        children: BTreeMap<String, Node>,
    }
    fn finish(name: String, path: String, node: Node) -> FolderNode {
        let mut children: Vec<FolderNode> = node
            .children
            .into_iter()
            .map(|(n, c)| {
                let p = if path.is_empty() {
                    n.clone()
                } else {
                    format!("{path}/{n}")
                };
                finish(n, p, c)
            })
            .collect();
        children.sort_by_key(|c| c.name.to_lowercase());
        let count = node.own + children.iter().map(|c| c.count).sum::<i64>();
        FolderNode {
            name,
            path,
            count,
            children,
        }
    }

    let mut root = Node::default();
    for (dir, n) in counts {
        let mut node = &mut root;
        for part in dir.split('/').filter(|p| !p.is_empty()) {
            node = node.children.entry(part.to_string()).or_default();
        }
        node.own += n;
    }
    finish(String::new(), String::new(), root)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::diff::diff;
    use crate::scan::walk::FoundFile;

    fn found(path: &str, size: i64) -> FoundFile {
        FoundFile {
            rel_path: path.into(),
            format: Format::Stl,
            size,
            mtime_ns: 1,
        }
    }

    fn scan(db: &mut Db, root: &Root, files: Vec<FoundFile>) -> Vec<Job> {
        let known = db.known_files(root.id).unwrap();
        db.apply_scan(root, &diff(&known, files)).unwrap()
    }

    fn finish(db: &mut Db, jobs: &[Job], hash_of: impl Fn(&Job) -> u8) {
        let results: Vec<JobResult> = jobs
            .iter()
            .map(|j| JobResult {
                file_id: j.file_id,
                size: j.size,
                mtime_ns: j.mtime_ns,
                hash: Some([hash_of(j); 32]),
                outcome: Ok(MeshMeta {
                    triangles: 12,
                    size: [1.0, 2.0, 3.0],
                    thumb: ThumbKind::Rendered,
                }),
            })
            .collect();
        db.apply_results(&results).unwrap();
    }

    fn all(db: &Db) -> Vec<ModelSummary> {
        db.query_models(&ModelQuery {
            limit: 100,
            ..Default::default()
        })
        .unwrap()
        .items
    }

    fn tag(db: &Db, file_id: i64, name: &str) {
        db.conn
            .execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [name])
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO file_tags (file_id, tag_id) SELECT ?1, id FROM tags WHERE name = ?2",
                params![file_id, name],
            )
            .unwrap();
    }

    fn tags_of(db: &Db, file_id: i64) -> Vec<String> {
        let mut stmt = db
            .conn
            .prepare("SELECT t.name FROM file_tags ft JOIN tags t ON t.id = ft.tag_id WHERE ft.file_id = ?1")
            .unwrap();
        stmt.query_map([file_id], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    }

    fn search(db: &Db, text: &str) -> Vec<i64> {
        let mut stmt = db
            .conn
            .prepare("SELECT rowid FROM search WHERE search MATCH ?1 ORDER BY rowid")
            .unwrap();
        stmt.query_map([format!("\"{text}\"")], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    }

    #[test]
    fn indexes_new_files_and_reports_metadata() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/models").unwrap();
        assert_eq!(
            db.add_root("/models").unwrap(),
            root,
            "adding twice is idempotent"
        );

        let jobs = scan(
            &mut db,
            &root,
            vec![found("b/Dragon.stl", 10), found("axe.stl", 5)],
        );
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().any(|j| j.path == Path::new("/models/b/Dragon.stl")));
        assert!(all(&db).iter().all(|m| m.status == "pending" && !m.has_thumb));

        finish(&mut db, &jobs, |_| 7);
        let models = all(&db);
        assert_eq!(
            models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["axe.stl", "Dragon.stl"]
        );
        let m = &models[1];
        assert_eq!(
            (m.status, m.triangles, m.dims, m.has_thumb),
            ("ok", Some(12), Some([1.0, 2.0, 3.0]), true)
        );
        assert_eq!(m.hash.as_deref(), Some("07".repeat(32).as_str()));

        // A second scan with no changes queues nothing.
        assert!(
            scan(
                &mut db,
                &root,
                vec![found("b/Dragon.stl", 10), found("axe.stl", 5)]
            )
            .is_empty()
        );
        assert_eq!(search(&db, "drag"), vec![m.id]);
    }

    #[test]
    fn stale_results_are_dropped() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let first = scan(&mut db, &root, vec![found("a.stl", 10)]);
        // The file changes again before its first job finishes.
        let second = scan(&mut db, &root, vec![found("a.stl", 11)]);
        finish(&mut db, &first, |_| 1);
        assert_eq!(all(&db)[0].status, "pending");
        finish(&mut db, &second, |_| 2);
        assert_eq!(all(&db)[0].hash.as_deref(), Some("02".repeat(32).as_str()));
    }

    #[test]
    fn errors_are_recorded() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(&mut db, &root, vec![found("bad.stl", 3)]);
        db.apply_results(&[JobResult {
            file_id: jobs[0].file_id,
            size: 3,
            mtime_ns: 1,
            hash: None,
            outcome: Err("file is truncated".into()),
        }])
        .unwrap();
        let m = &all(&db)[0];
        assert_eq!(
            (m.status, m.error.as_deref(), m.dims),
            ("error", Some("file is truncated"), None)
        );
        // Errors are settled: an unchanged file is not retried on every scan.
        assert!(scan(&mut db, &root, vec![found("bad.stl", 3)]).is_empty());
    }

    #[test]
    fn moved_file_keeps_its_row_and_tags() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(&mut db, &root, vec![found("old/benchy.stl", 10)]);
        finish(&mut db, &jobs, |_| 9);
        let id = jobs[0].file_id;
        tag(&db, id, "boats");

        // Moved and renamed outside the app: one scan sees it gone and a new file.
        let jobs = scan(&mut db, &root, vec![found("new/tugboat.stl", 10)]);
        assert_eq!(jobs.len(), 1);
        assert!(all(&db).iter().all(|m| m.name == "tugboat.stl"));
        finish(&mut db, &jobs, |_| 9);

        let models = all(&db);
        assert_eq!(models.len(), 1);
        assert_eq!(
            (models[0].id, models[0].rel_path.as_str()),
            (id, "new/tugboat.stl")
        );
        assert_eq!(tags_of(&db, id), ["boats"]);
        assert_eq!(search(&db, "tugboat"), vec![id]);
        assert!(search(&db, "benchy").is_empty());
    }

    #[test]
    fn edited_file_keeps_its_tags() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(&mut db, &root, vec![found("part.stl", 10)]);
        finish(&mut db, &jobs, |_| 1);
        tag(&db, jobs[0].file_id, "wip");
        let jobs = scan(&mut db, &root, vec![found("part.stl", 12)]);
        finish(&mut db, &jobs, |_| 2);
        assert_eq!(tags_of(&db, jobs[0].file_id), ["wip"]);
    }

    #[test]
    fn tags_follow_content_moved_across_roots() {
        let mut db = Db::open_in_memory().unwrap();
        let a = db.add_root("/a").unwrap();
        let b = db.add_root("/b").unwrap();
        let jobs = scan(&mut db, &a, vec![found("x.stl", 10)]);
        finish(&mut db, &jobs, |_| 5);
        let id = jobs[0].file_id;
        tag(&db, id, "keep");

        // Root b is scanned first and sees the file before a notices it is gone.
        let jobs_b = scan(&mut db, &b, vec![found("x.stl", 10)]);
        finish(&mut db, &jobs_b, |_| 5);
        assert_eq!(all(&db).len(), 2);
        scan(&mut db, &a, vec![]);

        let models = all(&db);
        assert_eq!(models.len(), 1);
        assert_eq!((models[0].id, models[0].root_id), (id, b.id));
        assert_eq!(tags_of(&db, id), ["keep"]);
    }

    #[test]
    fn duplicates_stay_separate() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(
            &mut db,
            &root,
            vec![found("a.stl", 10), found("copy of a.stl", 10)],
        );
        finish(&mut db, &jobs, |_| 3);
        assert_eq!(all(&db).len(), 2);
    }

    #[test]
    fn folder_filter_includes_subfolders_only() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        scan(
            &mut db,
            &root,
            vec![
                found("top.stl", 1),
                found("toys/car.stl", 1),
                found("toys/lego/brick.stl", 1),
                found("toys2/x.stl", 1),
            ],
        );
        let names = |dir: &str| -> Vec<String> {
            let q = ModelQuery {
                root_id: Some(root.id),
                dir: Some(dir.into()),
                offset: 0,
                limit: 50,
            };
            db.query_models(&q)
                .unwrap()
                .items
                .into_iter()
                .map(|m| m.name)
                .collect()
        };
        assert_eq!(names("toys"), ["brick.stl", "car.stl"]);
        assert_eq!(names("toys/lego"), ["brick.stl"]);
        assert_eq!(names("").len(), 4);

        let page = db
            .query_models(&ModelQuery {
                offset: 1,
                limit: 2,
                ..Default::default()
            })
            .unwrap();
        assert_eq!((page.total, page.items.len()), (4, 2));

        let tree = db.folder_tree(root.id).unwrap();
        assert_eq!(tree.count, 4);
        let toys = &tree.children[0];
        assert_eq!(
            (toys.name.as_str(), toys.path.as_str(), toys.count),
            ("toys", "toys", 2)
        );
        assert_eq!(toys.children[0].path, "toys/lego");
        assert_eq!(tree.children[1].name, "toys2");
    }

    #[test]
    fn resolves_file_locations_of_present_files_only() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/models").unwrap();
        let jobs = scan(&mut db, &root, vec![found("toys/car.stl", 1)]);
        let id = jobs[0].file_id;
        assert_eq!(
            db.file_location(id).unwrap(),
            Some((PathBuf::from("/models/toys/car.stl"), Format::Stl))
        );
        scan(&mut db, &root, vec![]);
        assert_eq!(db.file_location(id).unwrap(), None);
        assert_eq!(db.file_location(999).unwrap(), None);
    }

    #[test]
    fn removing_a_root_forgets_its_files() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        scan(&mut db, &root, vec![found("a.stl", 1)]);
        db.remove_root(root.id).unwrap();
        assert!(all(&db).is_empty());
        assert!(db.roots().unwrap().is_empty());
        assert!(search(&db, "a.stl").is_empty());
    }

    #[test]
    fn stale_thumbnails_are_requeued() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(&mut db, &root, vec![found("a.stl", 1)]);
        finish(&mut db, &jobs, |_| 4);
        assert_eq!(db.requeue_stale().unwrap(), 0);
        db.conn.execute("UPDATE meshes SET thumb_ver = 0", []).unwrap();
        assert!(db.mesh_meta(&[4; 32]).unwrap().is_none());
        assert_eq!(db.requeue_stale().unwrap(), 1);
        assert_eq!(scan(&mut db, &root, vec![found("a.stl", 1)]).len(), 1);
    }

    #[test]
    fn purge_drops_old_missing_rows_and_orphans() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(&mut db, &root, vec![found("a.stl", 1)]);
        finish(&mut db, &jobs, |_| 4);
        scan(&mut db, &root, vec![]);
        db.purge_missing(3600).unwrap();
        assert!(
            db.mesh_meta(&[4; 32]).unwrap().is_some(),
            "recently missing rows are kept"
        );
        db.purge_missing(-10).unwrap();
        assert!(db.mesh_meta(&[4; 32]).unwrap().is_none());
    }
}
