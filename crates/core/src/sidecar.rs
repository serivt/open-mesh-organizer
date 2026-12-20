//! The `.omt` file Save writes next to a model (`model.stl.omt`): what the app did
//! to it, so later it knows which parts are its own, such as the walls of the
//! cavities it hollowed, instead of guessing from the shape. Plain text, one fact per
//! line; lines it does not know are skipped, so newer files still read. It is bound
//! to the model by the model's BLAKE3 hash: a model changed elsewhere no longer
//! matches, and its notes are ignored.

use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "omt";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notes {
    /// Wall thickness of the hollowing, in mm.
    pub wall: Option<f32>,
    /// The cavities hollowed out, largest first.
    pub cavities: Vec<CavityNote>,
    /// Drain holes cut.
    pub holes: usize,
}

/// One cavity: its volume in mm³ and its wall, a run of the model's triangles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CavityNote {
    pub volume: f64,
    pub start: u32,
    pub count: u32,
}

/// Where the notes of the model at `model` go: its name with `.omt` added.
pub fn path_for(model: &Path) -> PathBuf {
    let mut name = model.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(EXTENSION);
    model.with_file_name(name)
}

/// The notes as written, bound to the model's bytes.
pub fn write(notes: &Notes, model: &[u8]) -> String {
    let mut out = format!("omt 1\nmodel {}\n", blake3::hash(model).to_hex());
    if let Some(wall) = notes.wall {
        out.push_str(&format!("wall {wall}\n"));
    }
    for c in &notes.cavities {
        out.push_str(&format!("cavity {} {} {}\n", c.volume, c.start, c.count));
    }
    if notes.holes > 0 {
        out.push_str(&format!("holes {}\n", notes.holes));
    }
    out
}

/// The notes in `text`, if they are notes and belong to the model's bytes.
pub fn read(text: &str, model: &[u8]) -> Option<Notes> {
    let mut lines = text.lines();
    if lines.next()?.split_whitespace().next()? != "omt" {
        return None;
    }
    let mut notes = Notes::default();
    let mut matches = false;
    for line in lines {
        let mut words = line.split_whitespace();
        match (words.next(), words.collect::<Vec<_>>().as_slice()) {
            (Some("model"), [hash]) => matches = *hash == blake3::hash(model).to_hex().as_str(),
            (Some("wall"), [wall]) => notes.wall = wall.parse().ok(),
            (Some("cavity"), [volume, start, count]) => notes.cavities.push(CavityNote {
                volume: volume.parse().ok()?,
                start: start.parse().ok()?,
                count: count.parse().ok()?,
            }),
            (Some("holes"), [holes]) => notes.holes = holes.parse().ok()?,
            _ => {}
        }
    }
    matches.then_some(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_read_back_for_their_model_only() {
        let notes = Notes {
            wall: Some(2.0),
            cavities: vec![CavityNote {
                volume: 1234.5,
                start: 100,
                count: 50,
            }],
            holes: 2,
        };
        let text = write(&notes, b"model bytes");
        assert_eq!(read(&text, b"model bytes"), Some(notes));
        assert_eq!(read(&text, b"changed elsewhere"), None);
        assert_eq!(read("not notes", b"model bytes"), None);
    }

    #[test]
    fn unknown_lines_are_skipped() {
        let text = write(&Notes::default(), b"m") + "colour red\n";
        assert_eq!(read(&text, b"m"), Some(Notes::default()));
    }

    #[test]
    fn notes_sit_next_to_the_model() {
        let path = Path::new("prints").join("cat.stl");
        assert_eq!(path_for(&path), Path::new("prints").join("cat.stl.omt"));
    }
}
