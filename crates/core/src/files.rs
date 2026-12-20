//! Renaming a model in place and saving the viewer's changes (Save, over the model
//! or as a copy where the user picks). With moving to the trash (`trash_models` in
//! the shell) these are the only changes the app makes to user files, and only when
//! the user asks. Errors are messages meant for the user.

use std::fs;
use std::path::{Path, PathBuf};

use crate::mesh::Format;

/// Renames the file at `path` within its folder and returns the new path.
/// The name must keep the format's extension, and an existing file is never replaced.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let new_name = valid_name(new_name)?;
    let old_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the current file name is not valid UTF-8")?;
    let format = Format::from_path(path).ok_or("not a supported model file")?;
    if Format::from_path(Path::new(new_name)) != Some(format) {
        return Err(format!("the name must end in .{}", format.name()));
    }
    if new_name == old_name {
        return Ok(path.to_path_buf());
    }
    let dir = path.parent().ok_or("the file has no folder")?;
    let target = dir.join(new_name);
    // On case-insensitive disks a case-only rename "finds" the file itself; it is
    // only a conflict if another entry has exactly the new name.
    let case_only = new_name.to_lowercase() == old_name.to_lowercase();
    if target.symlink_metadata().is_ok() && (!case_only || has_entry(dir, new_name)) {
        return Err(format!("\"{new_name}\" already exists in this folder"));
    }
    fs::rename(path, &target).map_err(|e| format!("cannot rename: {e}"))?;
    // The notes beside it follow; without them it is just a model the app did not save.
    let notes = crate::sidecar::path_for(path);
    if notes.is_file() {
        let _ = fs::rename(&notes, crate::sidecar::path_for(&target));
    }
    Ok(target)
}

/// A file name that works on every platform and that the scanner will index.
fn valid_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("the name is empty".into());
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err("the name cannot contain / \\ : * ? \" < > |".into());
    }
    if name.starts_with('.') {
        return Err("names starting with a dot are hidden and would not be shown".into());
    }
    if name.ends_with('.') {
        return Err("the name cannot end with a dot".into());
    }
    if name.len() > 255 {
        return Err("the name is too long".into());
    }
    // Reserved device names on Windows, with or without an extension.
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(format!("\"{name}\" is a reserved name on Windows"));
    }
    Ok(name)
}

fn has_entry(dir: &Path, name: &str) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| e.file_name() == name))
}

/// Writes `data` to `path`, replacing what is there: written next to it first and
/// moved into place, so a failure halfway never leaves a broken model.
pub fn save(path: &Path, data: &[u8]) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the file name is not valid UTF-8")?;
    let temp = path.with_file_name(format!(".{name}.saving"));
    let written = fs::write(&temp, data).and_then(|()| fs::rename(&temp, path));
    written.map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("cannot save {name}: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("omo-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saving_replaces_the_file_and_leaves_nothing_else() {
        let dir = temp_dir("save");
        let path = dir.join("a.stl");
        fs::write(&path, "old").unwrap();
        save(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn renames_in_place() {
        let dir = temp_dir("rename");
        let old = dir.join("a.stl");
        fs::write(&old, "x").unwrap();
        let new = rename(&old, "  Benchy v2.STL ").unwrap();
        assert_eq!(new, dir.join("Benchy v2.STL"));
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(&new).unwrap(), "x");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_follow_a_renamed_model() {
        let dir = temp_dir("notes");
        let old = dir.join("a.stl");
        fs::write(&old, "x").unwrap();
        fs::write(dir.join("a.stl.omt"), "omt 1").unwrap();
        rename(&old, "b.stl").unwrap();
        assert!(dir.join("b.stl.omt").is_file());
        assert!(!dir.join("a.stl.omt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn never_replaces_another_file() {
        let dir = temp_dir("conflict");
        fs::write(dir.join("a.stl"), "a").unwrap();
        fs::write(dir.join("b.stl"), "b").unwrap();
        assert!(
            rename(&dir.join("a.stl"), "b.stl")
                .unwrap_err()
                .contains("already exists")
        );
        assert_eq!(fs::read_to_string(dir.join("b.stl")).unwrap(), "b");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn allows_case_only_renames() {
        let dir = temp_dir("case");
        fs::write(dir.join("part.stl"), "x").unwrap();
        let new = rename(&dir.join("part.stl"), "Part.stl").unwrap();
        assert!(has_entry(&dir, "Part.stl"));
        assert!(!has_entry(&dir, "part.stl"));
        assert_eq!(new, dir.join("Part.stl"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_the_format() {
        let path = Path::new("x").join("model.3mf");
        assert!(rename(&path, "model.stl").unwrap_err().contains(".3mf"));
        assert!(rename(&path, "model").unwrap_err().contains(".3mf"));
    }

    #[test]
    fn rejects_unportable_names() {
        for bad in [
            "",
            "  ",
            "a/b.stl",
            "a\\b.stl",
            "a:b.stl",
            "a?.stl",
            ".hidden.stl",
            "x.stl.",
            "con.stl",
            "LPT1.stl",
        ] {
            assert!(valid_name(bad).is_err(), "{bad:?} should be rejected");
        }
        for good in ["a.stl", "Console.stl", "COM10.stl", "über teil (2).3mf"] {
            assert!(valid_name(good).is_ok(), "{good:?} should be accepted");
        }
    }
}
