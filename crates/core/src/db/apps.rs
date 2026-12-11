//! Programs the user picked to open models with, such as slicers. Paths come only
//! from the native file picker, so the frontend can refer to them by id but never
//! choose what gets run.

use std::path::Path;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::{Db, Result};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub id: i64,
    pub name: String,
    pub path: String,
}

impl Db {
    /// Every saved program, by name.
    pub fn apps(&self) -> Result<Vec<App>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, path FROM apps ORDER BY name COLLATE NOCASE")?;
        stmt.query_map([], |r| {
            Ok(App {
                id: r.get(0)?,
                name: r.get(1)?,
                path: r.get(2)?,
            })
        })?
        .collect()
    }

    pub fn app(&self, id: i64) -> Result<Option<App>> {
        self.conn
            .query_row("SELECT id, name, path FROM apps WHERE id = ?1", [id], |r| {
                Ok(App {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    path: r.get(2)?,
                })
            })
            .optional()
    }

    /// Saves a program, named after its file. Adding one twice returns the saved one.
    pub fn add_app(&mut self, path: &Path) -> Result<App> {
        let path = path.to_string_lossy();
        self.conn.execute(
            "INSERT OR IGNORE INTO apps (name, path) VALUES (?1, ?2)",
            params![app_name(&path), path],
        )?;
        self.conn
            .query_row("SELECT id, name, path FROM apps WHERE path = ?1", [&path], |r| {
                Ok(App {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    path: r.get(2)?,
                })
            })
    }

    pub fn remove_app(&mut self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM apps WHERE id = ?1", [id])?;
        Ok(())
    }
}

/// "ChiTuBox Basic" from ".../ChiTuBox Basic.app" or "...\\CHITUBOX_Basic.exe".
fn app_name(path: &str) -> String {
    let file = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path);
    let stem = match file.rsplit_once('.') {
        Some((stem, ext)) if ["app", "exe"].contains(&ext.to_ascii_lowercase().as_str()) => stem,
        _ => file,
    };
    stem.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_programs_once_and_names_them_by_file() {
        let mut db = Db::open_in_memory().unwrap();
        let chitubox = db.add_app(Path::new("/Applications/ChiTuBox Basic.app")).unwrap();
        assert_eq!(chitubox.name, "ChiTuBox Basic");
        let lychee = db.add_app(Path::new("/Applications/Lychee Slicer.app/")).unwrap();
        assert_eq!(lychee.name, "Lychee Slicer");
        let again = db.add_app(Path::new("/Applications/ChiTuBox Basic.app")).unwrap();
        assert_eq!(again.id, chitubox.id);
        assert_eq!(db.apps().unwrap().len(), 2);

        db.remove_app(chitubox.id).unwrap();
        assert_eq!(db.apps().unwrap(), std::slice::from_ref(&lychee));
        assert_eq!(db.app(chitubox.id).unwrap(), None);
        assert_eq!(db.app(lychee.id).unwrap(), Some(lychee));
    }

    #[test]
    fn names_windows_and_linux_programs() {
        assert_eq!(
            app_name(r"C:\Program Files\ChiTuBox\CHITUBOX_Basic.exe"),
            "CHITUBOX_Basic"
        );
        assert_eq!(app_name("/usr/bin/prusa-slicer"), "prusa-slicer");
        assert_eq!(app_name("/opt/Orca.Slicer"), "Orca.Slicer");
    }
}
