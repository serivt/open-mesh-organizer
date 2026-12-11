//! Decides what changed between the index and the disk, using path + size + mtime.

use std::collections::HashMap;

use super::walk::FoundFile;
use crate::db::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    pub id: i64,
    pub size: i64,
    pub mtime_ns: i64,
    pub status: Status,
}

#[derive(Debug, Default, PartialEq)]
pub struct Diff {
    pub new: Vec<FoundFile>,
    /// Existing rows that must be (re)processed.
    pub changed: Vec<(i64, FoundFile)>,
    pub missing: Vec<i64>,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.new.is_empty() && self.changed.is_empty() && self.missing.is_empty()
    }
}

pub fn diff(known: &HashMap<String, Known>, found: Vec<FoundFile>) -> Diff {
    let mut out = Diff::default();
    let mut seen = std::collections::HashSet::with_capacity(found.len());
    for f in found {
        match known.get(&f.rel_path) {
            None => out.new.push(f),
            Some(k) => {
                seen.insert(k.id);
                let same = k.size == f.size && k.mtime_ns == f.mtime_ns;
                // Pending rows were interrupted (e.g. the app quit mid-index).
                let settled = matches!(k.status, Status::Ok | Status::Error);
                if !(same && settled) {
                    out.changed.push((k.id, f));
                }
            }
        }
    }
    out.missing = known
        .values()
        .filter(|k| k.status != Status::Missing && !seen.contains(&k.id))
        .map(|k| k.id)
        .collect();
    out.missing.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Format;

    fn found(path: &str, size: i64, mtime_ns: i64) -> FoundFile {
        FoundFile {
            rel_path: path.into(),
            format: Format::Stl,
            size,
            mtime_ns,
            entry: None,
        }
    }

    fn known(entries: &[(&str, i64, i64, i64, Status)]) -> HashMap<String, Known> {
        entries
            .iter()
            .map(|&(p, id, size, mtime_ns, status)| {
                (
                    p.to_string(),
                    Known {
                        id,
                        size,
                        mtime_ns,
                        status,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn classifies_every_case() {
        let k = known(&[
            ("same.stl", 1, 10, 100, Status::Ok),
            ("grown.stl", 2, 10, 100, Status::Ok),
            ("touched.stl", 3, 10, 100, Status::Ok),
            ("gone.stl", 4, 10, 100, Status::Ok),
            ("interrupted.stl", 5, 10, 100, Status::Pending),
            ("broken.stl", 6, 10, 100, Status::Error),
            ("back.stl", 7, 10, 100, Status::Missing),
            ("still-gone.stl", 8, 10, 100, Status::Missing),
        ]);
        let d = diff(
            &k,
            vec![
                found("same.stl", 10, 100),
                found("grown.stl", 11, 100),
                found("touched.stl", 10, 101),
                found("interrupted.stl", 10, 100),
                found("broken.stl", 10, 100),
                found("back.stl", 10, 100),
                found("fresh.stl", 1, 1),
            ],
        );
        assert_eq!(d.new, vec![found("fresh.stl", 1, 1)]);
        let mut changed: Vec<i64> = d.changed.iter().map(|(id, _)| *id).collect();
        changed.sort_unstable();
        assert_eq!(changed, vec![2, 3, 5, 7]);
        assert_eq!(d.missing, vec![4]);
    }

    #[test]
    fn nothing_changed_is_empty() {
        let k = known(&[("a.stl", 1, 10, 100, Status::Ok)]);
        assert!(diff(&k, vec![found("a.stl", 10, 100)]).is_empty());
    }
}
