//! The app's only persistent state besides the thumbnail cache.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};

use crate::mesh::Format;
use crate::render::RENDERER_VERSION;
use crate::scan::diff::{Diff, Known};
use crate::scan::walk::split;
use crate::scan::{Job, JobResult};

mod apps;
mod groups;
pub use apps::App;
pub use groups::{Group, GroupSuggestion};

pub use rusqlite::Error;
pub type Result<T> = rusqlite::Result<T>;

/// Schema steps in order; `user_version` is how many have been applied.
const MIGRATIONS: [&str; 8] = [
    include_str!("schema.sql"),
    include_str!("migrate_2.sql"),
    include_str!("migrate_3.sql"),
    include_str!("migrate_4.sql"),
    include_str!("migrate_5.sql"),
    include_str!("migrate_6.sql"),
    include_str!("migrate_7.sql"),
    include_str!("migrate_8.sql"),
];
const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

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
#[serde(rename_all = "camelCase", default)]
pub struct ModelQuery {
    pub root_id: Option<i64>,
    /// Folder relative to the root; includes subfolders.
    pub dir: Option<String>,
    /// Words matched against name, folder and tag names; all must match.
    pub text: Option<String>,
    /// Models must carry every one of these tags.
    pub tag_ids: Vec<i64>,
    /// Only favorite models.
    pub favorites: bool,
    /// Only models with identical copies on disk, copies next to each other.
    pub duplicates: bool,
    /// Format names ("stl", "3mf"); models may have any of them. Empty means all.
    pub formats: Vec<String>,
    /// Only the parts of this group.
    pub group_id: Option<i64>,
    pub sort: Sort,
    pub descending: bool,
    /// Show each group as its first part only, except groups in `expanded`.
    pub collapse_groups: bool,
    pub expanded: Vec<i64>,
    pub offset: i64,
    pub limit: i64,
}

/// Order of the model grid. Ties fall back to the name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sort {
    #[default]
    Name,
    Size,
    /// Modification time on disk.
    Modified,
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
    pub tag_ids: Vec<i64>,
    pub favorite: bool,
    /// Files on disk with this exact content, this one included.
    pub copies: i64,
    /// Index path of the archive the model is in.
    pub archive: Option<String>,
    /// False for a part shown only because another part of its group matched.
    pub matched: bool,
    /// Set when the model is in a group with at least two parts on disk.
    pub group: Option<GroupInfo>,
    /// Stored names of the model's own guide images, in the order they were added.
    pub images: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupInfo {
    pub id: i64,
    pub name: String,
    /// 1-based position among the group's parts, by name.
    pub index: i64,
    /// Parts on disk.
    pub size: i64,
    /// Parts in the current result; a collapsed group stands for all of them.
    pub in_view: i64,
    /// Stored names of the group's guide images, in the order they were added.
    pub images: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateStats {
    /// Models whose content is on disk more than once, every copy counted.
    pub count: i64,
    /// Bytes taken by all copies but one of each.
    pub wasted: i64,
}

/// Files that can count as duplicates: on disk and hashed for their current content
/// (pending files may carry the hash of what they were before an edit).
const DUPLICATE: &str = "status IN (1, 2) AND hash IS NOT NULL";

/// The minimum needed to edit the tags of many models at once.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagTarget {
    pub id: i64,
    pub tag_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: i64,
    pub name: String,
    /// Models currently on disk that carry the tag.
    pub count: i64,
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
    /// Total size in bytes of those files.
    pub size: i64,
    /// An archive shown as a folder.
    pub archive: bool,
    pub children: Vec<FolderNode>,
}

/// Where to read a model: a file on disk, or an entry in an archive on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    /// The model file, or the archive it is in.
    pub path: PathBuf,
    pub format: Format,
    /// Path inside the archive.
    pub entry: Option<String>,
}

impl Location {
    pub fn read(&self) -> std::io::Result<Vec<u8>> {
        crate::archive::read(&self.path, self.entry.as_deref())
    }
}

/// SQL for the index path of the archive a file is in, NULL for a plain file.
const ARCHIVE: &str =
    "CASE WHEN entry IS NULL THEN NULL ELSE substr(rel_path, 1, length(rel_path) - length(entry) - 1) END";

/// The part of an index path that is on disk: the archive for a model inside one.
fn archive_path<'a>(rel_path: &'a str, entry: Option<&str>) -> &'a str {
    entry
        .and_then(|entry| rel_path.strip_suffix(entry))
        .and_then(|archive| archive.strip_suffix('/'))
        .unwrap_or(rel_path)
}

/// How many models on disk have a format.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FormatCount {
    pub format: &'static str,
    pub count: i64,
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

    fn init(mut conn: Connection) -> Result<Db> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISMATCH),
                Some(format!("index was created by a newer version (schema {version})")),
            ));
        }
        // Each step commits with its version, so an interrupted upgrade resumes.
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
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
            path: base.join(archive_path(&f.rel_path, f.entry.as_deref())),
            entry: f.entry.clone(),
            format: f.format,
            size: f.size,
            mtime_ns: f.mtime_ns,
        };

        for f in &diff.new {
            let (dir, name) = split(&f.rel_path);
            tx.execute(
                "INSERT INTO files (root_id, rel_path, dir, name, format, size, mtime_ns, entry, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
                params![
                    root.id,
                    f.rel_path,
                    dir,
                    name,
                    f.format as i64,
                    f.size,
                    f.mtime_ns,
                    f.entry
                ],
            )?;
            let id = tx.last_insert_rowid();
            index_search(&tx, id)?;
            jobs.push(job(id, f));
        }

        for (id, f) in &diff.changed {
            tx.execute(
                "UPDATE files SET format = ?2, size = ?3, mtime_ns = ?4, entry = ?5, status = 0,
                        error = NULL, missing_since = NULL
                 WHERE id = ?1",
                params![id, f.format as i64, f.size, f.mtime_ns, f.entry],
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
            // root, or a copy): hand this row's tags and favorite mark to it.
            let twin: Option<i64> = tx
                .query_row(
                    "SELECT p.id FROM files m JOIN files p ON p.hash = m.hash
                     WHERE m.id = ?1 AND p.id != m.id AND p.status IN (1, 2)
                       AND (m.favorite OR EXISTS (SELECT 1 FROM file_tags WHERE file_id = m.id))
                       AND NOT p.favorite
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
            "DELETE FROM model_groups WHERE id NOT IN (SELECT group_id FROM files WHERE group_id IS NOT NULL)",
            [],
        )?;
        self.conn.execute(
            "DELETE FROM meshes WHERE hash NOT IN (SELECT hash FROM files WHERE hash IS NOT NULL)",
            [],
        )?;
        Ok(())
    }

    // Queries

    /// A page of models. Folder, format and group narrow the set; text and tags select
    /// matches, and a match brings in the rest of its group. A group sits where its
    /// best-placed match would, with its other parts right after it.
    pub fn query_models(&self, q: &ModelQuery) -> Result<ModelPage> {
        let filter = model_filter(q);
        // Nothing to expand or hide: every narrowed model is shown, so count directly.
        let plain = filter.select.is_none() && !q.collapse_groups;
        let (hit, hit_args) = filter.select.unwrap_or(("1".into(), Vec::new()));
        let strict = filter.narrow.0;
        let mut args = hit_args;
        args.extend(filter.narrow.1);

        let cte = format!(
            "WITH base AS (
               SELECT f.id, f.group_id, ({hit}) AS hit, row_number() OVER (ORDER BY {order}) AS r
               FROM files f WHERE {strict}
             ),
             anchor AS (
               SELECT group_id, min(r) AS a FROM base WHERE hit AND group_id IS NOT NULL GROUP BY group_id
             ),
             shown AS (
               SELECT b.id, b.group_id, b.hit, coalesce(an.a, b.r) AS a,
                      row_number() OVER (PARTITION BY coalesce(an.a, b.r) ORDER BY b.hit DESC, b.r) AS pos,
                      count(*) OVER (PARTITION BY coalesce(an.a, b.r)) AS in_view
               FROM base b LEFT JOIN anchor an ON an.group_id = b.group_id
               WHERE b.hit OR an.a IS NOT NULL
             )",
            order = order_by(q),
        );
        let visible = if q.collapse_groups {
            let expanded = q
                .expanded
                .iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join(",");
            format!("(s.pos = 1 OR s.group_id IN ({expanded}))")
        } else {
            "1".into()
        };

        let total = if plain {
            self.conn.query_row(
                &format!("SELECT count(*) FROM files f WHERE {strict}"),
                params_from_iter(&args),
                |r| r.get(0),
            )?
        } else {
            self.conn.query_row(
                &format!("{cte} SELECT count(*) FROM shown s WHERE {visible}"),
                params_from_iter(&args),
                |r| r.get(0),
            )?
        };

        let mut stmt = self.conn.prepare_cached(&format!(
            "{cte}
             SELECT f.id, f.root_id, f.name, f.rel_path, f.format, f.size, lower(hex(f.hash)),
                    f.status, f.error, m.triangles, m.size_x, m.size_y, m.size_z, m.thumb,
                    (SELECT group_concat(tag_id) FROM file_tags WHERE file_id = f.id),
                    s.hit, f.group_id, g.name,
                    (SELECT count(*) FROM files p WHERE p.group_id = f.group_id AND p.status != 3),
                    (SELECT count(*) FROM files p WHERE p.group_id = f.group_id AND p.status != 3
                       AND (p.name COLLATE NOCASE < f.name COLLATE NOCASE
                            OR (p.name COLLATE NOCASE = f.name COLLATE NOCASE AND p.id < f.id))),
                    s.in_view,
                    (SELECT group_concat(image) FROM
                       (SELECT image FROM group_images WHERE group_id = f.group_id ORDER BY position)),
                    f.favorite,
                    CASE WHEN f.hash IS NULL OR f.status NOT IN (1, 2) THEN 1 ELSE
                      (SELECT count(*) FROM files d WHERE d.hash = f.hash AND d.status IN (1, 2)) END,
                    {ARCHIVE},
                    (SELECT group_concat(image) FROM
                       (SELECT image FROM file_images WHERE file_id = f.id ORDER BY position))
             FROM shown s JOIN files f ON f.id = s.id
             LEFT JOIN meshes m ON m.hash = f.hash
             LEFT JOIN model_groups g ON g.id = f.group_id
             WHERE {visible}
             ORDER BY s.a, s.pos
             LIMIT {} OFFSET {}",
            q.limit.clamp(0, 1000),
            q.offset.max(0)
        ))?;
        let items = stmt
            .query_map(params_from_iter(&args), |r| {
                let triangles: Option<i64> = r.get(9)?;
                let thumb: Option<i64> = r.get(13)?;
                let tag_ids: Option<String> = r.get(14)?;
                let group_id: Option<i64> = r.get(16)?;
                let group_size: i64 = r.get(18)?;
                Ok(ModelSummary {
                    id: r.get(0)?,
                    root_id: r.get(1)?,
                    name: r.get(2)?,
                    rel_path: r.get(3)?,
                    format: Format::from_i64(r.get(4)?).unwrap_or(Format::Stl).name(),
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
                    tag_ids: parse_ids(tag_ids),
                    favorite: r.get(22)?,
                    copies: r.get(23)?,
                    archive: r.get(24)?,
                    matched: r.get(15)?,
                    group: match group_id {
                        Some(id) if group_size >= 2 => Some(GroupInfo {
                            id,
                            name: r.get(17)?,
                            index: r.get::<_, i64>(19)? + 1,
                            size: group_size,
                            in_view: r.get(20)?,
                            images: image_list(r.get(21)?),
                        }),
                        _ => None,
                    },
                    images: image_list(r.get(25)?),
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        Ok(ModelPage { total, items })
    }

    // Tags

    /// Every model matching `q` (paging ignored) with its tags, e.g. a whole folder.
    pub fn tag_targets(&self, q: &ModelQuery) -> Result<Vec<TagTarget>> {
        let (filter, args) = model_filter(q).all();
        let mut stmt = self.conn.prepare(&format!(
            "SELECT f.id, (SELECT group_concat(tag_id) FROM file_tags WHERE file_id = f.id)
             FROM files f WHERE {filter}"
        ))?;
        stmt.query_map(params_from_iter(&args), |r| {
            Ok(TagTarget {
                id: r.get(0)?,
                tag_ids: parse_ids(r.get(1)?),
            })
        })?
        .collect()
    }

    pub fn tags(&self) -> Result<Vec<Tag>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.name,
                    (SELECT count(*) FROM file_tags ft JOIN files f ON f.id = ft.file_id
                     WHERE ft.tag_id = t.id AND f.status != 3)
             FROM tags t ORDER BY t.name COLLATE NOCASE",
        )?;
        stmt.query_map([], |r| {
            Ok(Tag {
                id: r.get(0)?,
                name: r.get(1)?,
                count: r.get(2)?,
            })
        })?
        .collect()
    }

    /// Every supported format with its number of models, including those with none.
    pub fn format_counts(&self) -> Result<Vec<FormatCount>> {
        let mut stmt = self
            .conn
            .prepare("SELECT format, count(*) FROM files WHERE status != 3 GROUP BY format")?;
        let counts: HashMap<i64, i64> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        Ok(Format::ALL
            .into_iter()
            .map(|f| FormatCount {
                format: f.name(),
                count: counts.get(&(f as i64)).copied().unwrap_or(0),
            })
            .collect())
    }

    /// Returns the existing tag if one with the same name (ignoring case) exists.
    pub fn create_tag(&self, name: &str) -> Result<Tag> {
        let name = tag_name(name)?;
        self.conn
            .execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [&name])?;
        let id: i64 = self
            .conn
            .query_row("SELECT id FROM tags WHERE name = ?1", [&name], |r| r.get(0))?;
        self.tags()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or(Error::QueryReturnedNoRows)
    }

    pub fn rename_tag(&mut self, id: i64, name: &str) -> Result<()> {
        let name = tag_name(name)?;
        let tx = self.conn.transaction()?;
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM tags WHERE name = ?1 AND id != ?2)",
            params![name, id],
            |r| r.get(0),
        )?;
        if taken {
            return Err(user_error(format!("a tag named \"{name}\" already exists")));
        }
        tx.execute("UPDATE tags SET name = ?2 WHERE id = ?1", params![id, name])?;
        let files = tagged_files(&tx, id)?;
        reindex(&tx, &files)?;
        tx.commit()
    }

    pub fn delete_tag(&mut self, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let files = tagged_files(&tx, id)?;
        tx.execute("DELETE FROM tags WHERE id = ?1", [id])?;
        reindex(&tx, &files)?;
        tx.commit()
    }

    /// Marks or unmarks several models as favorites.
    pub fn set_favorite(&mut self, file_ids: &[i64], favorite: bool) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut update = tx.prepare("UPDATE files SET favorite = ?2 WHERE id = ?1")?;
            for id in file_ids {
                update.execute(params![id, favorite])?;
            }
        }
        tx.commit()
    }

    /// Adds guide images (names from `ImageStore`) after the model's current ones.
    /// An image the model already has keeps its place.
    pub fn add_model_images(&mut self, id: i64, images: &[String]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM files WHERE id = ?1)", [id], |r| {
            r.get(0)
        })?;
        if !exists {
            return Err(user_error("the model is no longer indexed".into()));
        }
        {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO file_images (file_id, image, position)
                 SELECT ?1, ?2, coalesce(max(position) + 1, 0) FROM file_images WHERE file_id = ?1",
            )?;
            for image in images {
                insert.execute(params![id, image])?;
            }
        }
        tx.commit()
    }

    /// Removes one guide image from a model, or all of them with `None`.
    pub fn remove_model_image(&mut self, id: i64, image: Option<&str>) -> Result<()> {
        self.conn.execute(
            "DELETE FROM file_images WHERE file_id = ?1 AND (?2 IS NULL OR image = ?2)",
            params![id, image],
        )?;
        Ok(())
    }

    /// Guide images some group or model still uses; the rest can be deleted.
    pub fn images_in_use(&self) -> Result<HashSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT image FROM group_images UNION SELECT image FROM file_images")?;
        stmt.query_map([], |r| r.get(0))?.collect()
    }

    /// Models with identical copies on disk, and the space the extra copies take.
    pub fn duplicate_stats(&self) -> Result<DuplicateStats> {
        self.conn.query_row(
            &format!(
                "SELECT coalesce(sum(n), 0), coalesce(sum(size * (n - 1)), 0) FROM (
                   SELECT count(*) AS n, max(size) AS size FROM files
                   WHERE {DUPLICATE} GROUP BY hash HAVING n > 1)"
            ),
            [],
            |r| {
                Ok(DuplicateStats {
                    count: r.get(0)?,
                    wasted: r.get(1)?,
                })
            },
        )
    }

    /// Favorite models currently on disk.
    pub fn favorite_count(&self) -> Result<i64> {
        self.conn.query_row(
            "SELECT count(*) FROM files WHERE favorite AND status != 3",
            [],
            |r| r.get(0),
        )
    }

    /// Adds and removes tags on several models at once.
    pub fn set_tags(&mut self, file_ids: &[i64], add: &[i64], remove: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut insert =
                tx.prepare("INSERT OR IGNORE INTO file_tags (file_id, tag_id) VALUES (?1, ?2)")?;
            let mut delete = tx.prepare("DELETE FROM file_tags WHERE file_id = ?1 AND tag_id = ?2")?;
            for file in file_ids {
                for tag in add {
                    insert.execute([file, tag])?;
                }
                for tag in remove {
                    delete.execute([file, tag])?;
                }
            }
        }
        reindex(&tx, file_ids)?;
        tx.commit()
    }

    pub fn folder_tree(&self, root_id: i64) -> Result<FolderNode> {
        let mut stmt = self.conn.prepare(
            "SELECT dir, count(*), sum(size) FROM files WHERE root_id = ?1 AND status != 3 GROUP BY dir",
        )?;
        let counts: Vec<(String, i64, i64)> = stmt
            .query_map([root_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_>>()?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT DISTINCT {ARCHIVE} FROM files WHERE root_id = ?1 AND status != 3 AND entry IS NOT NULL"
        ))?;
        let archives: HashSet<String> = stmt.query_map([root_id], |r| r.get(0))?.collect::<Result<_>>()?;
        Ok(build_tree(&counts, &archives))
    }

    /// The model on disk at `path` (not inside an archive), if a root holds it.
    pub fn file_at(&self, path: &Path) -> Result<Option<i64>> {
        for root in self.roots()? {
            let Ok(rel) = path.strip_prefix(&root.path) else {
                continue;
            };
            let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
            let Some(parts) = parts else { continue };
            let id = self
                .conn
                .query_row(
                    "SELECT id FROM files WHERE root_id = ?1 AND rel_path = ?2 AND status != 3",
                    params![root.id, parts.join("/")],
                    |r| r.get(0),
                )
                .optional()?;
            if id.is_some() {
                return Ok(id);
            }
        }
        Ok(None)
    }

    /// Where a model that is currently on disk can be read from.
    pub fn file_location(&self, id: i64) -> Result<Option<Location>> {
        self.conn
            .query_row(
                "SELECT r.path, f.rel_path, f.format, f.entry FROM files f
                 JOIN roots r ON r.id = f.root_id
                 WHERE f.id = ?1 AND f.status != 3",
                [id],
                |r| {
                    let (rel_path, entry): (String, Option<String>) = (r.get(1)?, r.get(3)?);
                    let path =
                        PathBuf::from(r.get::<_, String>(0)?).join(archive_path(&rel_path, entry.as_deref()));
                    Ok((path, r.get::<_, i64>(2)?, entry))
                },
            )
            .optional()
            .map(|row| {
                row.and_then(|(path, format, entry)| {
                    Some(Location {
                        path,
                        format: Format::from_i64(format)?,
                        entry,
                    })
                })
            })
    }

    /// Records a rename the app just made, so the row (and its tags) follows at once
    /// instead of waiting for the watcher to match it by hash.
    pub fn file_renamed(&mut self, id: i64, new_name: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        let (root_id, dir): (i64, String) =
            tx.query_row("SELECT root_id, dir FROM files WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let rel_path = if dir.is_empty() {
            new_name.to_string()
        } else {
            format!("{dir}/{new_name}")
        };
        // A missing file that used to have this name is gone for good now.
        tx.execute(
            "DELETE FROM files WHERE root_id = ?1 AND rel_path = ?2 AND status = 3 AND id != ?3",
            params![root_id, rel_path, id],
        )?;
        // If the watcher indexed the new path first, leave it: the old row is
        // matched to it by hash once processed.
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM files WHERE root_id = ?1 AND rel_path = ?2 AND id != ?3)",
            params![root_id, rel_path, id],
            |r| r.get(0),
        )?;
        if !taken {
            tx.execute(
                "UPDATE files SET rel_path = ?2, name = ?3 WHERE id = ?1",
                params![id, rel_path, new_name],
            )?;
            index_search(&tx, id)?;
        }
        tx.commit()
    }

    /// Records that the app moved a file to the trash. The row stays as missing,
    /// so restoring the file brings its tags back.
    pub fn file_trashed(&mut self, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE files SET status = 3, missing_since = ?2 WHERE id = ?1",
            params![id, now()],
        )?;
        tx.execute("DELETE FROM search WHERE rowid = ?1", [id])?;
        tx.commit()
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
    // A group or favorite mark set on either row is kept. The entry is part of the
    // location: it is set when the content now sits in an archive, cleared when not.
    tx.execute(
        "UPDATE files SET group_id = coalesce(group_id, (SELECT group_id FROM files WHERE id = ?2)),
                favorite = favorite OR (SELECT favorite FROM files WHERE id = ?2),
                entry = (SELECT entry FROM files WHERE id = ?2)
         WHERE id = ?1",
        [keep, from],
    )?;
    // Guide images of `from` go after those of `keep`.
    tx.execute(
        "INSERT OR IGNORE INTO file_images (file_id, image, position)
         SELECT ?1, image, position + (SELECT coalesce(max(position) + 1, 0)
                                       FROM file_images WHERE file_id = ?1)
         FROM file_images WHERE file_id = ?2",
        [keep, from],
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

/// ORDER BY clause for a model query; the id makes paging stable.
fn order_by(q: &ModelQuery) -> String {
    if q.duplicates {
        // Copies together, the ones that waste the most space first.
        return "f.size DESC, f.hash, f.rel_path, f.id".into();
    }
    let dir = if q.descending { "DESC" } else { "ASC" };
    match q.sort {
        Sort::Name => format!("f.name COLLATE NOCASE {dir}, f.id {dir}"),
        Sort::Size => format!("f.size {dir}, f.name COLLATE NOCASE, f.id"),
        Sort::Modified => format!("f.mtime_ns {dir}, f.name COLLATE NOCASE, f.id"),
    }
}

/// SQL conditions with their arguments, ANDed together.
type Conditions = (String, Vec<Value>);

struct Filter {
    /// Folder, format, group, duplicates and presence: what can be shown at all.
    narrow: Conditions,
    /// Text, tags and favorites: what matches. A match brings in its whole group.
    select: Option<Conditions>,
}

impl Filter {
    /// Both parts as one condition, for queries that do not expand groups.
    fn all(self) -> Conditions {
        let (mut sql, mut args) = self.narrow;
        if let Some((select, select_args)) = self.select {
            sql = format!("{sql} AND {select}");
            args.extend(select_args);
        }
        (sql, args)
    }
}

fn model_filter(q: &ModelQuery) -> Filter {
    let mut sql = vec!["f.status != 3".to_string()];
    let mut args: Vec<Value> = Vec::new();

    if let Some(root) = q.root_id {
        sql.push("f.root_id = ?".into());
        args.push(root.into());
    }
    if let Some(dir) = q.dir.as_deref().filter(|d| !d.is_empty()) {
        sql.push("(f.dir = ? OR substr(f.dir, 1, length(?) + 1) = ? || '/')".into());
        args.extend([dir, dir, dir].map(|d| Value::Text(d.into())));
    }
    if let Some(group) = q.group_id {
        sql.push("f.group_id = ?".into());
        args.push(group.into());
    }
    let mut formats: Vec<i64> = q
        .formats
        .iter()
        .filter_map(|f| Format::from_name(f))
        .map(|f| f as i64)
        .collect();
    formats.sort_unstable();
    formats.dedup();
    if !formats.is_empty() {
        sql.push(format!("f.format IN ({})", vec!["?"; formats.len()].join(", ")));
        args.extend(formats.into_iter().map(Value::from));
    }
    if q.duplicates {
        sql.push(format!(
            "f.status IN (1, 2) AND f.hash IN (
               SELECT hash FROM files WHERE {DUPLICATE} GROUP BY hash HAVING count(*) > 1)"
        ));
    }
    let narrow = (sql.join(" AND "), args);

    let mut sql: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    // The trigram index needs at least three characters; shorter words use LIKE.
    let words: Vec<&str> = q.text.as_deref().unwrap_or("").split_whitespace().collect();
    let (long, short): (Vec<&str>, Vec<&str>) = words.into_iter().partition(|w| w.chars().count() >= 3);
    if !long.is_empty() {
        let fts = long
            .iter()
            .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");
        sql.push("f.id IN (SELECT rowid FROM search WHERE search MATCH ?)".into());
        args.push(fts.into());
    }
    for word in short {
        sql.push(
            "(f.name LIKE ? ESCAPE '\\' OR f.dir LIKE ? ESCAPE '\\' OR EXISTS (
               SELECT 1 FROM file_tags ft JOIN tags t ON t.id = ft.tag_id
               WHERE ft.file_id = f.id AND t.name LIKE ? ESCAPE '\\') OR EXISTS (
               SELECT 1 FROM model_groups g WHERE g.id = f.group_id AND g.name LIKE ? ESCAPE '\\'))"
                .into(),
        );
        let escaped = word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%{escaped}%");
        args.extend([0, 1, 2, 3].map(|_| Value::Text(pattern.clone())));
    }

    let mut tags = q.tag_ids.clone();
    tags.sort_unstable();
    tags.dedup();
    if !tags.is_empty() {
        let placeholders = vec!["?"; tags.len()].join(", ");
        sql.push(format!(
            "f.id IN (SELECT file_id FROM file_tags WHERE tag_id IN ({placeholders})
                      GROUP BY file_id HAVING count(*) = {})",
            tags.len()
        ));
        args.extend(tags.into_iter().map(Value::from));
    }
    if q.favorites {
        sql.push("f.favorite".into());
    }
    let select = (!sql.is_empty()).then(|| (sql.join(" AND "), args));
    Filter { narrow, select }
}

/// Parses a `group_concat` of ids.
fn parse_ids(list: Option<String>) -> Vec<i64> {
    list.map(|s| s.split(',').filter_map(|id| id.parse().ok()).collect())
        .unwrap_or_default()
}

/// Stored image names from `group_concat`; they never contain commas.
fn image_list(list: Option<String>) -> Vec<String> {
    list.map(|s| s.split(',').map(String::from).collect())
        .unwrap_or_default()
}

fn tag_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match name.chars().count() {
        0 => Err(user_error("tag name is empty".into())),
        65.. => Err(user_error("tag name is longer than 64 characters".into())),
        _ => Ok(name),
    }
}

fn tagged_files(tx: &Transaction, tag_id: i64) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare("SELECT file_id FROM file_tags WHERE tag_id = ?1")?;
    stmt.query_map([tag_id], |r| r.get(0))?.collect()
}

fn reindex(tx: &Transaction, file_ids: &[i64]) -> Result<()> {
    file_ids.iter().try_for_each(|id| index_search(tx, *id))
}

/// An error whose message is meant for the user.
fn user_error(msg: String) -> Error {
    Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
        Some(msg),
    )
}

/// (Re)writes the full-text row of a file from its current name, folder, tags and group.
/// Missing files have no row, so they never show up in searches.
fn index_search(tx: &Transaction, id: i64) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO search (rowid, name, dir, tags, grp)
         SELECT f.id, f.name, f.dir,
                coalesce((SELECT group_concat(t.name, ' ') FROM file_tags ft
                          JOIN tags t ON t.id = ft.tag_id WHERE ft.file_id = f.id), ''),
                coalesce((SELECT name FROM model_groups WHERE id = f.group_id), '')
         FROM files f WHERE f.id = ?1 AND f.status != 3",
        [id],
    )?;
    Ok(())
}

/// Builds the folder tree from per-folder (dir, file count, bytes) rows.
fn build_tree(counts: &[(String, i64, i64)], archives: &HashSet<String>) -> FolderNode {
    #[derive(Default)]
    struct Node {
        own: i64,
        own_size: i64,
        children: BTreeMap<String, Node>,
    }
    fn finish(name: String, path: String, node: Node, archives: &HashSet<String>) -> FolderNode {
        let mut children: Vec<FolderNode> = node
            .children
            .into_iter()
            .map(|(n, c)| {
                let p = if path.is_empty() {
                    n.clone()
                } else {
                    format!("{path}/{n}")
                };
                finish(n, p, c, archives)
            })
            .collect();
        children.sort_by_key(|c| c.name.to_lowercase());
        let count = node.own + children.iter().map(|c| c.count).sum::<i64>();
        let size = node.own_size + children.iter().map(|c| c.size).sum::<i64>();
        FolderNode {
            archive: archives.contains(&path),
            name,
            path,
            count,
            size,
            children,
        }
    }

    let mut root = Node::default();
    for (dir, n, size) in counts {
        let mut node = &mut root;
        for part in dir.split('/').filter(|p| !p.is_empty()) {
            node = node.children.entry(part.to_string()).or_default();
        }
        node.own += n;
        node.own_size += size;
    }
    finish(String::new(), String::new(), root, archives)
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

    pub(super) fn found(path: &str, size: i64) -> FoundFile {
        FoundFile {
            rel_path: path.into(),
            format: Format::Stl,
            size,
            mtime_ns: 1,
            entry: None,
        }
    }

    pub(super) fn scan(db: &mut Db, root: &Root, files: Vec<FoundFile>) -> Vec<Job> {
        let known = db.known_files(root.id).unwrap();
        db.apply_scan(root, &diff(&known, files)).unwrap()
    }

    pub(super) fn finish(db: &mut Db, jobs: &[Job], hash_of: impl Fn(&Job) -> u8) {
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
                found("toys/car.stl", 20),
                found("toys/lego/brick.stl", 300),
                found("toys2/x.stl", 4000),
            ],
        );
        let names = |dir: &str| -> Vec<String> {
            let q = ModelQuery {
                root_id: Some(root.id),
                dir: Some(dir.into()),
                limit: 50,
                ..Default::default()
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
        assert_eq!((tree.count, tree.size), (4, 4321));
        let toys = &tree.children[0];
        assert_eq!(
            (toys.name.as_str(), toys.path.as_str(), toys.count, toys.size),
            ("toys", "toys", 2, 320)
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
            Some(Location {
                path: PathBuf::from("/models/toys/car.stl"),
                format: Format::Stl,
                entry: None
            })
        );
        scan(&mut db, &root, vec![]);
        assert_eq!(db.file_location(id).unwrap(), None);
        assert_eq!(db.file_location(999).unwrap(), None);
    }

    fn library(db: &mut Db) -> HashMap<&'static str, i64> {
        let root = db.add_root("/lib").unwrap();
        let jobs = scan(
            db,
            &root,
            vec![
                found("toys/Dragon_v2.stl", 1),
                found("toys/benchy.stl", 2),
                found("home/vase 50%.stl", 3),
                found("home/hook.stl", 4),
            ],
        );
        finish(db, &jobs, |j| j.size as u8);
        jobs.iter()
            .map(|j| {
                let name = j.path.file_stem().unwrap().to_str().unwrap();
                let key = ["Dragon_v2", "benchy", "vase 50%", "hook"]
                    .into_iter()
                    .find(|k| *k == name)
                    .unwrap();
                (key, j.file_id)
            })
            .collect()
    }

    fn find(db: &Db, text: &str, tag_ids: &[i64]) -> Vec<String> {
        let q = ModelQuery {
            text: Some(text.into()),
            tag_ids: tag_ids.to_vec(),
            limit: 50,
            ..Default::default()
        };
        let page = db.query_models(&q).unwrap();
        assert_eq!(page.total as usize, page.items.len());
        page.items.into_iter().map(|m| m.name).collect()
    }

    #[test]
    fn text_search_matches_names_folders_and_tags() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db);
        assert_eq!(find(&db, "drag", &[]), ["Dragon_v2.stl"]);
        assert_eq!(find(&db, "DRAGON", &[]), ["Dragon_v2.stl"], "case-insensitive");
        assert_eq!(find(&db, "agon", &[]), ["Dragon_v2.stl"], "substring");
        assert_eq!(find(&db, "toys", &[]), ["benchy.stl", "Dragon_v2.stl"], "folder");
        assert_eq!(
            find(&db, "toys bench", &[]),
            ["benchy.stl"],
            "all words must match"
        );
        assert_eq!(find(&db, "v2", &[]), ["Dragon_v2.stl"], "short words use LIKE");
        assert_eq!(
            find(&db, "%", &[]),
            ["vase 50%.stl"],
            "LIKE wildcards are literal"
        );
        assert_eq!(find(&db, "\"quoted\"", &[]), Vec::<String>::new());
        assert_eq!(find(&db, "   ", &[]).len(), 4, "blank text matches everything");

        let tag = db.create_tag("Gifts").unwrap();
        db.set_tags(&[ids["hook"]], &[tag.id], &[]).unwrap();
        assert_eq!(find(&db, "gift", &[]), ["hook.stl"]);
        assert_eq!(find(&db, "gi", &[]), ["hook.stl"], "short words also match tags");
    }

    #[test]
    fn favorites_filter_count_and_follow_moves() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db);
        db.set_favorite(&[ids["hook"], ids["benchy"]], true).unwrap();
        let favorites = |db: &Db, text: &str| -> Vec<String> {
            let q = ModelQuery {
                text: Some(text.into()),
                favorites: true,
                limit: 50,
                ..Default::default()
            };
            db.query_models(&q)
                .unwrap()
                .items
                .into_iter()
                .map(|m| m.name)
                .collect()
        };
        assert_eq!(favorites(&db, ""), ["benchy.stl", "hook.stl"]);
        assert_eq!(favorites(&db, "toys"), ["benchy.stl"], "combines with search");
        assert_eq!(db.favorite_count().unwrap(), 2);
        assert!(all(&db).iter().any(|m| m.name == "hook.stl" && m.favorite));

        db.set_favorite(&[ids["benchy"]], false).unwrap();
        assert_eq!(favorites(&db, ""), ["hook.stl"]);

        // Moved outside the app: the mark stays with the content.
        let root = db.roots().unwrap()[0].clone();
        let moved = vec![
            found("toys/Dragon_v2.stl", 1),
            found("toys/benchy.stl", 2),
            found("home/vase 50%.stl", 3),
            found("shelf/hook.stl", 4),
        ];
        let jobs = scan(&mut db, &root, moved);
        finish(&mut db, &jobs, |j| j.size as u8);
        assert_eq!(favorites(&db, ""), ["hook.stl"]);
        assert!(
            all(&db)
                .iter()
                .any(|m| m.rel_path == "shelf/hook.stl" && m.id == ids["hook"])
        );

        db.file_trashed(ids["hook"]).unwrap();
        assert_eq!(db.favorite_count().unwrap(), 0, "missing files are not counted");
    }

    #[test]
    fn models_keep_their_own_guide_images_and_follow_moves() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db);
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let images = |db: &Db, id: i64| {
            all(db)
                .into_iter()
                .find(|m| m.id == id)
                .map(|m| m.images)
                .unwrap_or_default()
        };
        db.add_model_images(ids["hook"], &names(&["front.png", "back.jpg"]))
            .unwrap();
        db.add_model_images(ids["hook"], &names(&["front.png", "side.webp"]))
            .unwrap();
        assert_eq!(images(&db, ids["hook"]), ["front.png", "back.jpg", "side.webp"]);
        assert!(images(&db, ids["benchy"]).is_empty());
        assert!(db.add_model_images(999, &names(&["x.png"])).is_err());

        db.remove_model_image(ids["hook"], Some("back.jpg")).unwrap();
        assert_eq!(images(&db, ids["hook"]), ["front.png", "side.webp"]);

        // Moved outside the app: the images stay with the content.
        let root = db.roots().unwrap()[0].clone();
        let moved = vec![
            found("toys/Dragon_v2.stl", 1),
            found("toys/benchy.stl", 2),
            found("home/vase 50%.stl", 3),
            found("shelf/hook.stl", 4),
        ];
        let jobs = scan(&mut db, &root, moved);
        finish(&mut db, &jobs, |j| j.size as u8);
        assert_eq!(images(&db, ids["hook"]), ["front.png", "side.webp"]);

        // Group and model images are both kept from the sweep.
        let g = db
            .create_group("Pair", &[ids["benchy"], ids["Dragon_v2"]])
            .unwrap();
        db.add_group_images(g.id, &names(&["front.png", "kit.png"]))
            .unwrap();
        let in_use = db.images_in_use().unwrap();
        assert_eq!(in_use.len(), 3);
        db.remove_model_image(ids["hook"], None).unwrap();
        assert!(images(&db, ids["hook"]).is_empty());
        assert_eq!(db.images_in_use().unwrap().len(), 2);

        // Dropping a long-missing row frees its images.
        db.add_model_images(ids["hook"], &names(&["gone.png"])).unwrap();
        db.file_trashed(ids["hook"]).unwrap();
        db.purge_missing(-10).unwrap();
        assert!(!db.images_in_use().unwrap().contains("gone.png"));
    }

    #[test]
    fn finds_duplicates_and_the_space_they_waste() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(
            &mut db,
            &root,
            vec![
                found("a/benchy.stl", 10),
                found("b/benchy copy.stl", 10),
                found("c/boat.stl", 10),
                found("big/dragon.stl", 50),
                found("old/dragon.stl", 50),
                found("unique.stl", 7),
            ],
        );
        // Same content, same hash: the boats and the dragons.
        finish(&mut db, &jobs, |j| j.size as u8);
        let duplicates = |db: &Db| -> Vec<(String, i64)> {
            let q = ModelQuery {
                duplicates: true,
                limit: 50,
                ..Default::default()
            };
            db.query_models(&q)
                .unwrap()
                .items
                .into_iter()
                .map(|m| (m.rel_path, m.copies))
                .collect()
        };
        assert_eq!(
            duplicates(&db),
            [
                ("big/dragon.stl".into(), 2),
                ("old/dragon.stl".into(), 2),
                ("a/benchy.stl".into(), 3),
                ("b/benchy copy.stl".into(), 3),
                ("c/boat.stl".into(), 3),
            ]
        );
        assert_eq!(
            db.duplicate_stats().unwrap(),
            DuplicateStats {
                count: 5,
                wasted: 50 + 2 * 10
            }
        );
        assert!(all(&db).iter().any(|m| m.name == "unique.stl" && m.copies == 1));

        // Trashing a copy leaves the other one unique.
        let old = all(&db)
            .into_iter()
            .find(|m| m.rel_path == "old/dragon.stl")
            .unwrap();
        db.file_trashed(old.id).unwrap();
        assert_eq!(duplicates(&db).len(), 3);
        assert_eq!(db.duplicate_stats().unwrap().wasted, 20);
    }

    #[test]
    fn models_in_archives_are_located_and_follow_extraction() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/lib").unwrap();
        let in_zip = |path: &str, entry: &str| FoundFile {
            entry: Some(entry.into()),
            ..found(path, 5)
        };
        let jobs = scan(
            &mut db,
            &root,
            vec![in_zip("packs/dragon.zip/parts/head.stl", "parts/head.stl")],
        );
        assert_eq!(jobs[0].path, Path::new("/lib").join("packs/dragon.zip"));
        assert_eq!(jobs[0].entry.as_deref(), Some("parts/head.stl"));
        finish(&mut db, &jobs, |_| 7);
        let id = jobs[0].file_id;
        tag(&db, id, "dragons");

        let location = db.file_location(id).unwrap().unwrap();
        assert_eq!(location.path, Path::new("/lib").join("packs/dragon.zip"));
        assert_eq!(location.entry.as_deref(), Some("parts/head.stl"));
        let model = &all(&db)[0];
        assert_eq!(model.archive.as_deref(), Some("packs/dragon.zip"));
        assert_eq!(model.name, "head.stl");

        let tree = db.folder_tree(root.id).unwrap();
        let packs = &tree.children[0];
        assert!(!packs.archive);
        assert_eq!(
            (packs.children[0].name.as_str(), packs.children[0].archive),
            ("dragon.zip", true)
        );
        assert_eq!(
            search(&db, "dragon.zip"),
            vec![id],
            "the archive name is searchable"
        );

        // Extracted next to it and the archive deleted: same row, tags kept.
        let jobs = scan(&mut db, &root, vec![found("packs/dragon/parts/head.stl", 5)]);
        finish(&mut db, &jobs, |_| 7);
        let models = all(&db);
        assert_eq!(models.len(), 1);
        assert_eq!((models[0].id, models[0].archive.as_deref()), (id, None));
        assert_eq!(tags_of(&db, id), ["dragons"]);
        let location = db.file_location(id).unwrap().unwrap();
        assert_eq!(
            location.path,
            Path::new("/lib").join("packs/dragon/parts/head.stl")
        );
        assert_eq!(location.entry, None);
    }

    #[test]
    fn tag_filter_requires_every_tag() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db);
        let red = db.create_tag("red").unwrap().id;
        let big = db.create_tag("big").unwrap().id;
        db.set_tags(&[ids["Dragon_v2"], ids["benchy"]], &[red], &[])
            .unwrap();
        db.set_tags(&[ids["Dragon_v2"], ids["hook"]], &[big], &[])
            .unwrap();

        assert_eq!(find(&db, "", &[red]), ["benchy.stl", "Dragon_v2.stl"]);
        assert_eq!(find(&db, "", &[red, big]), ["Dragon_v2.stl"]);
        assert_eq!(
            find(&db, "", &[red, red]),
            ["benchy.stl", "Dragon_v2.stl"],
            "duplicates ignored"
        );
        assert_eq!(find(&db, "bench", &[big]), Vec::<String>::new());

        let dragon = all(&db).into_iter().find(|m| m.id == ids["Dragon_v2"]).unwrap();
        let mut tag_ids = dragon.tag_ids;
        tag_ids.sort_unstable();
        assert_eq!(tag_ids, [red, big]);
    }

    #[test]
    fn tags_can_be_created_renamed_and_deleted() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db);
        let tag = db.create_tag("  Space   ships ").unwrap();
        assert_eq!((tag.name.as_str(), tag.count), ("Space ships", 0));
        assert_eq!(
            db.create_tag("space ships").unwrap().id,
            tag.id,
            "names are case-insensitive"
        );
        assert!(db.create_tag("   ").is_err());
        assert!(db.create_tag(&"x".repeat(65)).is_err());

        db.set_tags(&[ids["benchy"], ids["hook"]], &[tag.id], &[])
            .unwrap();
        assert_eq!(db.tags().unwrap()[0].count, 2);
        db.set_tags(&[ids["hook"]], &[], &[tag.id]).unwrap();
        assert_eq!(db.tags().unwrap()[0].count, 1);

        db.rename_tag(tag.id, "Boats").unwrap();
        assert_eq!(
            find(&db, "boats", &[]),
            ["benchy.stl"],
            "renaming reindexes search"
        );
        assert!(find(&db, "ships", &[]).is_empty());
        let other = db.create_tag("Other").unwrap();
        let err = db.rename_tag(other.id, "boats").unwrap_err();
        assert_eq!(err.to_string(), "a tag named \"boats\" already exists");

        db.delete_tag(tag.id).unwrap();
        assert!(find(&db, "boats", &[]).is_empty());
        assert_eq!(db.tags().unwrap().len(), 1);
        assert!(all(&db).iter().all(|m| m.tag_ids.is_empty()));
    }

    #[test]
    fn folder_targets_cover_subfolders_and_carry_tags() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db);
        let red = db.create_tag("red").unwrap().id;
        db.set_tags(&[ids["benchy"]], &[red], &[]).unwrap();

        let q = |dir: &str| ModelQuery {
            root_id: Some(db.roots().unwrap()[0].id),
            dir: Some(dir.into()),
            ..Default::default()
        };
        let mut toys = db.tag_targets(&q("toys")).unwrap();
        toys.sort_by_key(|t| t.id);
        let mut expected = vec![
            TagTarget {
                id: ids["Dragon_v2"],
                tag_ids: vec![],
            },
            TagTarget {
                id: ids["benchy"],
                tag_ids: vec![red],
            },
        ];
        expected.sort_by_key(|t| t.id);
        assert_eq!(toys, expected);
        // Paging does not apply: a folder is tagged as a whole.
        assert_eq!(db.tag_targets(&q("")).unwrap().len(), 4);
    }

    #[test]
    fn upgrades_a_version_1_index_and_keeps_search_working() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        // Every later step is applied on top and must keep existing data.
        conn.execute_batch(
            "INSERT INTO roots (id, path, added_at) VALUES (1, '/r', 0);
             INSERT INTO files (id, root_id, rel_path, dir, name, format, size, mtime_ns, status)
             VALUES (7, 1, 'toys/dragon.stl', 'toys', 'dragon.stl', 1, 1, 1, 1);
             INSERT INTO search (rowid, name, dir, tags) VALUES (7, 'dragon.stl', 'toys', '');",
        )
        .unwrap();

        let db = Db::init(conn).unwrap();
        let version: i64 = db
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let found = db
            .query_models(&ModelQuery {
                text: Some("dragon".into()),
                limit: 5,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.items[0].id, 7);
        assert!(found.items[0].group.is_none());
    }

    #[test]
    fn moves_a_single_guide_image_into_the_image_list() {
        let conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..3] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 3).unwrap();
        conn.execute_batch("INSERT INTO model_groups (id, name, image) VALUES (4, 'Kit', 'a.png');")
            .unwrap();

        let db = Db::init(conn).unwrap();
        assert_eq!(
            db.images_in_use().unwrap(),
            std::collections::HashSet::from(["a.png".to_string()])
        );
    }

    #[test]
    fn sorts_by_name_size_or_modification_time() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let file = |path: &str, size: i64, mtime_ns: i64| FoundFile {
            mtime_ns,
            ..found(path, size)
        };
        scan(
            &mut db,
            &root,
            vec![file("b.stl", 30, 1), file("A.stl", 10, 3), file("c.stl", 20, 2)],
        );
        let names = |sort: Sort, descending: bool| -> Vec<String> {
            let q = ModelQuery {
                sort,
                descending,
                limit: 10,
                ..Default::default()
            };
            db.query_models(&q)
                .unwrap()
                .items
                .into_iter()
                .map(|m| m.name)
                .collect()
        };
        assert_eq!(
            names(Sort::Name, false),
            ["A.stl", "b.stl", "c.stl"],
            "case-insensitive"
        );
        assert_eq!(names(Sort::Name, true), ["c.stl", "b.stl", "A.stl"]);
        assert_eq!(names(Sort::Size, true), ["b.stl", "c.stl", "A.stl"]);
        assert_eq!(names(Sort::Modified, true), ["A.stl", "c.stl", "b.stl"]);
        assert_eq!(names(Sort::Modified, false), ["b.stl", "c.stl", "A.stl"]);
    }

    #[test]
    fn filters_and_counts_by_format() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let mut files = vec![found("a.stl", 1), found("b.stl", 2), found("c.3mf", 3)];
        files[2].format = Format::ThreeMf;
        let jobs = scan(&mut db, &root, files);
        finish(&mut db, &jobs, |j| j.size as u8);

        let names = |formats: &[&str]| {
            let page = db
                .query_models(&ModelQuery {
                    formats: formats.iter().map(|f| f.to_string()).collect(),
                    limit: 10,
                    ..Default::default()
                })
                .unwrap();
            page.items.into_iter().map(|m| m.name).collect::<Vec<_>>()
        };
        assert_eq!(names(&["3mf"]), ["c.3mf"]);
        assert_eq!(names(&["stl"]).len(), 2);
        assert_eq!(names(&["stl", "3mf"]).len(), 3);
        // Unknown names are ignored rather than matching nothing.
        assert_eq!(names(&["step"]).len(), 3);

        let counts = db.format_counts().unwrap();
        assert_eq!(
            counts.iter().map(|c| (c.format, c.count)).collect::<Vec<_>>(),
            [("stl", 2), ("3mf", 1), ("obj", 0), ("ctp", 0), ("blend", 0)]
        );
    }

    #[test]
    fn renamed_files_keep_their_row_and_tags() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(
            &mut db,
            &root,
            vec![found("toys/old.stl", 1), found("toys/ghost.stl", 2)],
        );
        finish(&mut db, &jobs, |j| j.size as u8);
        let id = jobs[0].file_id;
        let tag = db.create_tag("red").unwrap();
        db.set_tags(&[id], &[tag.id], &[]).unwrap();
        // ghost.stl vanishes; its name is free again.
        scan(&mut db, &root, vec![found("toys/old.stl", 1)]);

        db.file_renamed(id, "ghost.stl").unwrap();
        let models = all(&db);
        assert_eq!(models.len(), 1);
        assert_eq!(
            (models[0].id, models[0].rel_path.as_str()),
            (id, "toys/ghost.stl")
        );
        assert_eq!(models[0].tag_ids, vec![tag.id]);
        // The next scan sees the same path, size and mtime: nothing to do.
        assert!(scan(&mut db, &root, vec![found("toys/ghost.stl", 1)]).is_empty());
        let search = |text: &str| {
            db.query_models(&ModelQuery {
                text: Some(text.into()),
                limit: 10,
                ..Default::default()
            })
            .unwrap()
            .total
        };
        assert_eq!((search("ghost"), search("old")), (1, 0));
    }

    #[test]
    fn trashed_files_hide_but_keep_tags_for_a_restore() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(&mut db, &root, vec![found("a.stl", 1)]);
        finish(&mut db, &jobs, |_| 7);
        let tag = db.create_tag("red").unwrap();
        db.set_tags(&[jobs[0].file_id], &[tag.id], &[]).unwrap();

        db.file_trashed(jobs[0].file_id).unwrap();
        assert!(all(&db).is_empty());
        // Put back from the trash: same content shows up again.
        let jobs = scan(&mut db, &root, vec![found("a.stl", 1)]);
        finish(&mut db, &jobs, |_| 7);
        assert_eq!(all(&db)[0].tag_ids, vec![tag.id]);
    }

    #[test]
    fn tag_counts_and_search_skip_missing_files() {
        let mut db = Db::open_in_memory().unwrap();
        let root = db.add_root("/r").unwrap();
        let jobs = scan(&mut db, &root, vec![found("gone.stl", 1)]);
        finish(&mut db, &jobs, |_| 1);
        let tag = db.create_tag("keep").unwrap();
        db.set_tags(&[jobs[0].file_id], &[tag.id], &[]).unwrap();
        scan(&mut db, &root, vec![]);
        assert_eq!(db.tags().unwrap()[0].count, 0);
        // Renaming reindexes tagged files; the missing one must stay out of search.
        db.rename_tag(tag.id, "kept").unwrap();
        assert!(search(&db, "kept").is_empty());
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
