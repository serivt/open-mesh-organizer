//! Thin Tauri shell: wires the core indexer to commands, events and the `omo://`
//! protocol. All logic lives in `omo-core`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use omo_core::db::{
    App, Db, DuplicateStats, FolderNode, FormatCount, Group, GroupSuggestion, Location, ModelPage,
    ModelQuery, Root, Tag, TagTarget,
};
use omo_core::images::{self, ImageStore};
use omo_core::mesh::wire;
use omo_core::scan::indexer::{Events, Indexer};
use omo_core::thumbs::{ThumbCache, mime_type};
use serde::{Deserialize, Serialize};
use tauri::http::{Response, StatusCode, header};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_dialog::DialogExt;

struct AppState {
    /// Connection for commands; the indexer owns its own writer.
    db: Mutex<Db>,
    indexer: Indexer,
    thumbs: ThumbCache,
    images: ImageStore,
    /// Copies of models taken out of archives for other programs to open; emptied
    /// at startup.
    extracted: PathBuf,
}

impl AppState {
    /// Deletes guide images no group or model uses any more.
    fn sweep_images(&self) -> CmdResult<()> {
        let in_use = self.db.lock().map_err(err)?.images_in_use().map_err(err)?;
        self.images.sweep(&in_use).map_err(err)
    }
}

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Serialize)]
struct Progress {
    done: usize,
    total: usize,
}

struct TauriEvents(AppHandle);

impl Events for TauriEvents {
    fn progress(&self, done: usize, total: usize) {
        let _ = self.0.emit("scan:progress", Progress { done, total });
    }

    fn models_changed(&self) {
        let _ = self.0.emit("models:changed", ());
    }
}

#[tauri::command(async)]
fn list_roots(state: State<AppState>) -> CmdResult<Vec<Root>> {
    state.db.lock().map_err(err)?.roots().map_err(err)
}

#[tauri::command(async)]
fn add_root(state: State<AppState>, path: String) -> CmdResult<Root> {
    let path = Path::new(&path);
    if !path.is_dir() {
        return Err(format!("{} is not a folder", path.display()));
    }
    let path = path.to_str().ok_or("folder path is not valid UTF-8")?;
    let root = state.db.lock().map_err(err)?.add_root(path).map_err(err)?;
    state.indexer.scan_root(root.id);
    Ok(root)
}

#[tauri::command(async)]
fn remove_root(state: State<AppState>, id: i64) -> CmdResult<()> {
    state.db.lock().map_err(err)?.remove_root(id).map_err(err)?;
    state.indexer.root_removed(id);
    Ok(())
}

#[tauri::command(async)]
fn folder_tree(state: State<AppState>, root_id: i64) -> CmdResult<FolderNode> {
    state.db.lock().map_err(err)?.folder_tree(root_id).map_err(err)
}

#[tauri::command(async)]
fn query_models(state: State<AppState>, query: ModelQuery) -> CmdResult<ModelPage> {
    state.db.lock().map_err(err)?.query_models(&query).map_err(err)
}

#[tauri::command(async)]
fn format_counts(state: State<AppState>) -> CmdResult<Vec<FormatCount>> {
    state.db.lock().map_err(err)?.format_counts().map_err(err)
}

#[tauri::command(async)]
fn list_tags(state: State<AppState>) -> CmdResult<Vec<Tag>> {
    state.db.lock().map_err(err)?.tags().map_err(err)
}

/// Every model in a folder (subfolders included) with its tags.
#[tauri::command(async)]
fn folder_tag_targets(state: State<AppState>, root_id: i64, dir: String) -> CmdResult<Vec<TagTarget>> {
    let query = ModelQuery {
        root_id: Some(root_id),
        dir: Some(dir),
        ..Default::default()
    };
    state.db.lock().map_err(err)?.tag_targets(&query).map_err(err)
}

#[tauri::command(async)]
fn create_tag(state: State<AppState>, name: String) -> CmdResult<Tag> {
    state.db.lock().map_err(err)?.create_tag(&name).map_err(err)
}

#[tauri::command(async)]
fn rename_tag(state: State<AppState>, id: i64, name: String) -> CmdResult<()> {
    state.db.lock().map_err(err)?.rename_tag(id, &name).map_err(err)
}

#[tauri::command(async)]
fn delete_tag(state: State<AppState>, id: i64) -> CmdResult<()> {
    state.db.lock().map_err(err)?.delete_tag(id).map_err(err)
}

#[tauri::command(async)]
fn set_tags(state: State<AppState>, file_ids: Vec<i64>, add: Vec<i64>, remove: Vec<i64>) -> CmdResult<()> {
    state
        .db
        .lock()
        .map_err(err)?
        .set_tags(&file_ids, &add, &remove)
        .map_err(err)
}

#[tauri::command(async)]
fn set_favorite(state: State<AppState>, file_ids: Vec<i64>, favorite: bool) -> CmdResult<()> {
    state
        .db
        .lock()
        .map_err(err)?
        .set_favorite(&file_ids, favorite)
        .map_err(err)
}

#[tauri::command(async)]
fn duplicate_stats(state: State<AppState>) -> CmdResult<DuplicateStats> {
    state.db.lock().map_err(err)?.duplicate_stats().map_err(err)
}

#[tauri::command(async)]
fn favorite_count(state: State<AppState>) -> CmdResult<i64> {
    state.db.lock().map_err(err)?.favorite_count().map_err(err)
}

#[tauri::command(async)]
fn list_groups(state: State<AppState>) -> CmdResult<Vec<Group>> {
    state.db.lock().map_err(err)?.groups().map_err(err)
}

#[tauri::command(async)]
fn create_group(state: State<AppState>, name: String, file_ids: Vec<i64>) -> CmdResult<Group> {
    state
        .db
        .lock()
        .map_err(err)?
        .create_group(&name, &file_ids)
        .map_err(err)
}

#[tauri::command(async)]
fn add_to_group(state: State<AppState>, group_id: i64, file_ids: Vec<i64>) -> CmdResult<()> {
    state
        .db
        .lock()
        .map_err(err)?
        .add_to_group(group_id, &file_ids)
        .map_err(err)
}

#[tauri::command(async)]
fn remove_from_group(state: State<AppState>, file_ids: Vec<i64>) -> CmdResult<()> {
    state
        .db
        .lock()
        .map_err(err)?
        .remove_from_group(&file_ids)
        .map_err(err)
}

#[tauri::command(async)]
fn rename_group(state: State<AppState>, id: i64, name: String) -> CmdResult<()> {
    state.db.lock().map_err(err)?.rename_group(id, &name).map_err(err)
}

#[tauri::command(async)]
fn delete_group(state: State<AppState>, id: i64) -> CmdResult<()> {
    state.db.lock().map_err(err)?.delete_group(id).map_err(err)
}

/// Copies the chosen pictures into the app's data and adds them to the group's guide
/// images. Returns their stored names.
#[tauri::command(async)]
fn add_group_images(state: State<AppState>, group_id: i64, paths: Vec<String>) -> CmdResult<Vec<String>> {
    let names = paths
        .iter()
        .map(|p| state.images.import(Path::new(p)))
        .collect::<Result<Vec<_>, _>>()?;
    let added = state.db.lock().map_err(err)?.add_group_images(group_id, &names);
    // Copies of a failed add would otherwise linger until the next start.
    state.sweep_images()?;
    added.map_err(err)?;
    Ok(names)
}

/// Removes one guide image from a group, or all of them when `name` is absent.
#[tauri::command(async)]
fn remove_group_image(state: State<AppState>, group_id: i64, name: Option<String>) -> CmdResult<()> {
    state
        .db
        .lock()
        .map_err(err)?
        .remove_group_image(group_id, name.as_deref())
        .map_err(err)?;
    state.sweep_images()
}

/// Copies the chosen pictures into the app's data and adds them to the model's own
/// guide images. Returns their stored names.
#[tauri::command(async)]
fn add_model_images(state: State<AppState>, id: i64, paths: Vec<String>) -> CmdResult<Vec<String>> {
    let names = paths
        .iter()
        .map(|p| state.images.import(Path::new(p)))
        .collect::<Result<Vec<_>, _>>()?;
    let added = state.db.lock().map_err(err)?.add_model_images(id, &names);
    // Copies of a failed add would otherwise linger until the next start.
    state.sweep_images()?;
    added.map_err(err)?;
    Ok(names)
}

/// Removes one guide image from a model, or all of them when `name` is absent.
#[tauri::command(async)]
fn remove_model_image(state: State<AppState>, id: i64, name: Option<String>) -> CmdResult<()> {
    state
        .db
        .lock()
        .map_err(err)?
        .remove_model_image(id, name.as_deref())
        .map_err(err)?;
    state.sweep_images()
}

#[tauri::command(async)]
fn group_suggestions(state: State<AppState>, root_id: i64, dir: String) -> CmdResult<Vec<GroupSuggestion>> {
    state
        .db
        .lock()
        .map_err(err)?
        .group_suggestions(root_id, &dir)
        .map_err(err)
}

/// Every part of these groups with its tags, to tag whole groups at once.
#[tauri::command(async)]
fn group_tag_targets(state: State<AppState>, group_ids: Vec<i64>) -> CmdResult<Vec<TagTarget>> {
    let db = state.db.lock().map_err(err)?;
    let mut targets = Vec::new();
    for id in group_ids {
        let query = ModelQuery {
            group_id: Some(id),
            ..Default::default()
        };
        targets.extend(db.tag_targets(&query).map_err(err)?);
    }
    Ok(targets)
}

/// Where a model that is currently on disk can be read from.
fn location(state: &AppState, id: i64) -> CmdResult<Location> {
    let location = state.db.lock().map_err(err)?.file_location(id).map_err(err)?;
    location.ok_or_else(|| "the model is no longer on disk".into())
}

/// The file on disk holding a model: the model itself, or the archive it is in.
fn model_path(state: &AppState, id: i64) -> CmdResult<PathBuf> {
    Ok(location(state, id)?.path)
}

/// Path of a model file the app may rename or trash; never one inside an archive,
/// which would mean rewriting the archive.
fn editable_path(state: &AppState, id: i64) -> CmdResult<PathBuf> {
    let location = location(state, id)?;
    match location.entry {
        None => Ok(location.path),
        Some(_) => Err("models inside an archive cannot be renamed or moved to the trash".into()),
    }
}

/// A path another program can open: the model itself, or for a model inside an
/// archive, a copy taken out into the app's own data.
fn openable_path(state: &AppState, id: i64) -> CmdResult<PathBuf> {
    let location = location(state, id)?;
    let Some(entry) = &location.entry else {
        return Ok(location.path);
    };
    let name = Path::new(entry).file_name().ok_or("invalid name")?;
    let path = state.extracted.join(id.to_string()).join(name);
    let data = location
        .read()
        .map_err(|e| format!("cannot read the archive: {e}"))?;
    let written = std::fs::create_dir_all(path.parent().unwrap_or(&state.extracted))
        .and_then(|()| std::fs::write(&path, data));
    match written {
        Ok(()) => Ok(path),
        // Still open in a program that locks it (Windows): the copy there is current.
        Err(_) if path.is_file() => Ok(path),
        Err(e) => Err(format!("cannot take the model out of the archive: {e}")),
    }
}

/// Path of a folder inside a root; `dir` is '/'-separated and relative.
fn folder_path(state: &AppState, root_id: i64, dir: &str) -> CmdResult<PathBuf> {
    let root = state.db.lock().map_err(err)?.root(root_id).map_err(err)?;
    let mut path = PathBuf::from(root.ok_or("folder not found")?.path);
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        if part == "." || part == ".." {
            return Err("invalid folder".into());
        }
        path.push(part);
    }
    Ok(path)
}

/// Opens a model with the program the system associates with it (e.g. a slicer).
#[tauri::command(async)]
fn open_model(state: State<AppState>, id: i64) -> CmdResult<()> {
    tauri_plugin_opener::open_path(openable_path(&state, id)?, None::<&str>).map_err(err)
}

#[tauri::command(async)]
fn list_apps(state: State<AppState>) -> CmdResult<Vec<App>> {
    state.db.lock().map_err(err)?.apps().map_err(err)
}

/// Asks for a program with the native picker and saves it; `None` if cancelled.
/// The path never comes from the page, so it cannot choose what gets run.
#[tauri::command(async)]
fn add_app(app: AppHandle, state: State<AppState>) -> CmdResult<Option<App>> {
    let mut picker = app.dialog().file().set_title("Choose an app to open models with");
    picker = if cfg!(target_os = "macos") {
        picker
            .add_filter("Applications", &["app"])
            .set_directory("/Applications")
    } else if cfg!(windows) {
        picker.add_filter("Programs", &["exe"])
    } else {
        picker
    };
    let Some(picked) = picker.blocking_pick_file() else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(err)?;
    let valid = if cfg!(target_os = "macos") {
        path.extension().is_some_and(|e| e == "app") && path.is_dir()
    } else {
        path.is_file()
    };
    if !valid {
        return Err("that is not an app".into());
    }
    state
        .db
        .lock()
        .map_err(err)?
        .add_app(&path)
        .map(Some)
        .map_err(err)
}

#[tauri::command(async)]
fn remove_app(state: State<AppState>, id: i64) -> CmdResult<()> {
    state.db.lock().map_err(err)?.remove_app(id).map_err(err)
}

/// Opens models with a saved program.
#[tauri::command(async)]
fn open_with(state: State<AppState>, app_id: i64, ids: Vec<i64>) -> CmdResult<()> {
    let program = state.db.lock().map_err(err)?.app(app_id).map_err(err)?;
    let program = program.ok_or("app not found")?;
    if !Path::new(&program.path).exists() {
        return Err(format!("{} is no longer at {}", program.name, program.path));
    }
    for id in ids {
        tauri_plugin_opener::open_path(openable_path(&state, id)?, Some(&program.path)).map_err(err)?;
    }
    Ok(())
}

/// Shows a model in Finder, Explorer or the file manager; for a model inside an
/// archive, the archive.
#[tauri::command(async)]
fn reveal_model(state: State<AppState>, id: i64) -> CmdResult<()> {
    tauri_plugin_opener::reveal_item_in_dir(model_path(&state, id)?).map_err(err)
}

#[tauri::command(async)]
fn reveal_folder(state: State<AppState>, root_id: i64, dir: String) -> CmdResult<()> {
    tauri_plugin_opener::reveal_item_in_dir(folder_path(&state, root_id, &dir)?).map_err(err)
}

/// Renames a model on disk, within its folder.
#[tauri::command(async)]
fn rename_model(state: State<AppState>, id: i64, name: String) -> CmdResult<()> {
    let path = editable_path(&state, id)?;
    let new_path = omo_core::files::rename(&path, &name)?;
    let new_name = new_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid name")?;
    state
        .db
        .lock()
        .map_err(err)?
        .file_renamed(id, new_name)
        .map_err(err)
}

/// Moves models to the system trash. Returns how many were moved; the first
/// failure stops the rest.
#[tauri::command(async)]
fn trash_models(state: State<AppState>, ids: Vec<i64>) -> CmdResult<usize> {
    // Checked up front so a selection with an archived model changes nothing.
    let paths = ids
        .iter()
        .map(|id| editable_path(&state, *id))
        .collect::<CmdResult<Vec<_>>>()?;
    for (done, (id, path)) in ids.iter().zip(paths).enumerate() {
        trash_file(&path).map_err(|e| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("cannot move {name} to the trash ({done} moved): {e}")
        })?;
        // The notes the app saved beside it go along.
        let notes = omo_core::sidecar::path_for(&path);
        if notes.is_file() {
            let _ = trash_file(&notes);
        }
        state.db.lock().map_err(err)?.file_trashed(*id).map_err(err)?;
    }
    Ok(ids.len())
}

fn trash_file(path: &Path) -> Result<(), trash::Error> {
    #[allow(unused_mut)]
    let mut trash = trash::TrashContext::default();
    // Asking Finder (the default) needs an Automation permission prompt.
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        trash.set_delete_method(DeleteMethod::NsFileManager);
    }
    trash.delete(path)
}

/// The viewer's changes to save, in the file's coordinates (`omo_core::export::Edits`).
#[derive(Deserialize)]
struct SaveEdits {
    /// Cavities the model already has, from its notes, and whether each was filled.
    #[serde(default)]
    cavities: Vec<SaveCavity>,
    repaired: bool,
    hollow: Option<SaveHollow>,
    holes: Vec<SaveHole>,
    scale: [f32; 3],
    rotation: [f32; 3],
}

impl SaveEdits {
    fn into_edits(self) -> omo_core::export::Edits {
        omo_core::export::Edits {
            cavities: self
                .cavities
                .into_iter()
                .map(|c| {
                    let note = omo_core::sidecar::CavityNote {
                        volume: c.volume,
                        start: c.start,
                        count: c.count,
                    };
                    (note, c.filled)
                })
                .collect(),
            repaired: self.repaired,
            hollow: self.hollow.map(|h| omo_core::export::Hollowing {
                wall: h.wall,
                filled: h.filled,
            }),
            holes: self
                .holes
                .into_iter()
                .map(|h| omo_core::export::Hole {
                    at: h.at,
                    dir: h.dir,
                    length: h.length,
                    diameter: h.diameter,
                })
                .collect(),
            scale: self.scale,
            rotation: self.rotation,
        }
    }
}

#[derive(Deserialize)]
struct SaveCavity {
    volume: f64,
    start: u32,
    count: u32,
    filled: bool,
}

#[derive(Deserialize)]
struct SaveHollow {
    wall: f32,
    filled: Vec<usize>,
}

#[derive(Deserialize)]
struct SaveHole {
    at: [f32; 3],
    dir: [f32; 3],
    length: f32,
    diameter: f32,
}

/// The viewer's cuts and the changes they cut (`omo_core::cut`), for `cut/{file id}`
/// and `save_parts`: planes in the file's coordinates, sizes in mm.
#[derive(Deserialize)]
struct CutPlan {
    edits: SaveEdits,
    cuts: Vec<PlanCut>,
    fit: PlanFit,
}

#[derive(Deserialize)]
struct PlanCut {
    origin: [f32; 3],
    normal: [f32; 3],
    radius: f32,
    connector: PlanConnector,
}

#[derive(Deserialize)]
struct PlanConnector {
    shape: PlanShape,
    diameter: f32,
    length: f32,
    side: PlanSide,
    #[serde(default)]
    pair: bool,
    /// Where on the face, in the file's coordinates.
    #[serde(default)]
    at: Option<[f32; 3]>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum PlanShape {
    None,
    Round,
    Square,
    Magnet,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum PlanSide {
    Smaller,
    Front,
    Back,
}

#[derive(Deserialize)]
struct PlanFit {
    clearance: f32,
    gap: f32,
}

/// Most cuts in one plan.
const MAX_CUTS: usize = 64;

impl CutPlan {
    /// The model at `location` with the changes made and cut apart.
    fn parts(self, location: &Location) -> Result<omo_core::export::Parts, String> {
        use omo_core::cut::{Connector, Cut, Fit, PinSide, Shape};
        let finite = |v: &[f32]| v.iter().all(|c| c.is_finite());
        if self.cuts.len() > MAX_CUTS {
            return Err(format!("at most {MAX_CUTS} cuts"));
        }
        let cuts: Vec<Cut> = self
            .cuts
            .iter()
            .filter(|c| finite(&c.origin) && finite(&c.normal) && c.radius.is_finite())
            .map(|c| Cut {
                origin: c.origin,
                normal: c.normal,
                radius: c.radius,
                connector: Connector {
                    shape: match c.connector.shape {
                        PlanShape::None => Shape::None,
                        PlanShape::Round => Shape::Round,
                        PlanShape::Square => Shape::Square,
                        PlanShape::Magnet => Shape::Magnet,
                    },
                    diameter: c.connector.diameter.clamp(0.5, 100.0),
                    length: c.connector.length.clamp(0.5, 100.0),
                    side: match c.connector.side {
                        PlanSide::Smaller => PinSide::Smaller,
                        PlanSide::Front => PinSide::Front,
                        PlanSide::Back => PinSide::Back,
                    },
                    pair: c.connector.pair,
                    at: c.connector.at.filter(|p| finite(p)),
                },
            })
            .collect();
        let fit = Fit {
            clearance: self.fit.clearance.clamp(0.0, 5.0),
            gap: self.fit.gap.clamp(0.0, 20.0),
        };
        let edits = self.edits.into_edits();
        if edits.scale.iter().any(|s| !(0.01..=10.0).contains(&s.abs())) {
            return Err("scale out of range".into());
        }
        let data = location
            .read()
            .map_err(|e| format!("cannot read the model: {e}"))?;
        wire::with_model(location.format, &data, |m| {
            omo_core::export::parts(m, &edits, &cuts, fit)
        })
        .map_err(|e| e.to_string())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    /// File name saved to.
    name: String,
    /// Holes that could not be cut and were left out.
    failed_holes: usize,
}

/// Saves a model with the viewer's changes made: over the model itself, or as a
/// copy where the user picks in the save dialog, which opens in the model's folder.
/// None when the dialog is cancelled. Writes STL, 3MF or OBJ.
#[tauri::command(async)]
fn save_model(
    app: AppHandle,
    state: State<AppState>,
    id: i64,
    edits: SaveEdits,
    copy: bool,
) -> CmdResult<Option<Saved>> {
    use omo_core::mesh::Format;
    let location = location(&state, id)?;
    let writable = |f: Option<Format>| matches!(f, Some(Format::Stl | Format::ThreeMf | Format::Obj));
    let target = if copy {
        let shown = location
            .entry
            .as_deref()
            .map_or(location.path.as_path(), Path::new);
        let stem = shown.file_stem().and_then(|s| s.to_str()).unwrap_or("model");
        let ext = if writable(Format::from_path(shown)) {
            shown.extension().and_then(|e| e.to_str()).unwrap_or("stl")
        } else {
            "stl"
        };
        let mut picker = app
            .dialog()
            .file()
            .set_title("Save a copy")
            .set_file_name(format!("{stem} (edited).{ext}"))
            .add_filter("STL", &["stl"])
            .add_filter("3MF", &["3mf"])
            .add_filter("OBJ", &["obj"]);
        if let Some(folder) = location.path.parent() {
            picker = picker.set_directory(folder);
        }
        let Some(picked) = picker.blocking_save_file() else {
            return Ok(None);
        };
        picked.into_path().map_err(err)?
    } else {
        if location.entry.is_some() {
            return Err("models inside an archive can only be saved as a copy".into());
        }
        location.path.clone()
    };
    let format = Format::from_path(&target);
    if !writable(format) {
        return Err(if copy {
            "save as .stl, .3mf or .obj".into()
        } else {
            "this format can only be saved as a copy (.stl, .3mf or .obj)".into()
        });
    }
    let edits = edits.into_edits();
    let data = location
        .read()
        .map_err(|e| format!("cannot read the model: {e}"))?;
    let saved =
        wire::with_model(location.format, &data, |m| omo_core::export::apply(m, &edits)).map_err(err)?;
    let bytes = match format {
        Some(Format::ThreeMf) => omo_core::export::write_3mf(&saved.mesh),
        Some(Format::Obj) => omo_core::export::write_obj(&saved.mesh),
        _ => omo_core::export::write_stl(&saved.mesh),
    };
    omo_core::files::save(&target, &bytes)?;
    // What was done, beside it, so the app knows its cavities when it opens it again.
    let notes = omo_core::sidecar::write(&saved.notes, &bytes);
    omo_core::files::save(&omo_core::sidecar::path_for(&target), notes.as_bytes())?;
    let failed_holes = saved.failed;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    Ok(Some(Saved { name, failed_holes }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedParts {
    /// File names saved to, in the folder.
    names: Vec<String>,
    folder: String,
    /// Holes that could not be cut and were left out.
    failed_holes: usize,
}

/// Saves the pieces of a model cut in the viewer: all in one file picked in the
/// save dialog (laid out in a row; a 3MF keeps each piece an object of its own), or
/// each in a file of its own (`format`: stl, 3mf or obj) in a folder picked in the
/// dialog, named after the model and never over another file, then grouped once
/// indexed. None when the dialog is cancelled.
#[tauri::command(async)]
fn save_parts(
    app: AppHandle,
    state: State<AppState>,
    id: i64,
    plan: CutPlan,
    together: bool,
    format: String,
) -> CmdResult<Option<SavedParts>> {
    use omo_core::mesh::{Format, Mesh};
    let location = location(&state, id)?;
    let shown = location
        .entry
        .as_deref()
        .map_or(location.path.as_path(), Path::new);
    let stem = shown
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("model")
        .to_string();
    let ext = match format.as_str() {
        "stl" | "3mf" | "obj" => format.as_str(),
        _ => return Err("save as .stl, .3mf or .obj".into()),
    };
    let mut dialog = app.dialog().file();
    if let Some(folder) = location.path.parent() {
        dialog = dialog.set_directory(folder);
    }
    let target = if together {
        let picked = dialog
            .set_title("Save the parts in one file")
            .set_file_name(format!("{stem} parts.{ext}"))
            .add_filter("3MF", &["3mf"])
            .add_filter("STL", &["stl"])
            .add_filter("OBJ", &["obj"])
            .blocking_save_file();
        let Some(picked) = picked else {
            return Ok(None);
        };
        picked.into_path().map_err(err)?
    } else {
        let Some(picked) = dialog
            .set_title("Save the parts in a folder")
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        picked.into_path().map_err(err)?
    };
    let rotation = plan.edits.rotation;
    let mut parts = plan.parts(&location)?;
    if parts.pieces.len() < 2 {
        return Err("the cuts do not divide the model".into());
    }
    let mesh_of = |tris: &[omo_core::mesh::Triangle]| {
        let mut mesh = Mesh::default();
        for t in tris {
            mesh.push(t);
        }
        mesh
    };
    if together {
        let format = Format::from_path(&target);
        omo_core::export::lay_out(&mut parts.pieces, rotation, true);
        let meshes: Vec<Mesh> = parts.pieces.iter().map(|p| mesh_of(p)).collect();
        let bytes = match format {
            Some(Format::ThreeMf) => omo_core::export::write_3mf_objects(
                &meshes.iter().collect::<Vec<_>>(),
                Some(&format!("{stem} part")),
            ),
            Some(Format::Stl | Format::Obj) => {
                let mut all = Mesh::default();
                for m in &meshes {
                    all.positions.extend_from_slice(&m.positions);
                }
                if format == Some(Format::Obj) {
                    omo_core::export::write_obj(&all)
                } else {
                    omo_core::export::write_stl(&all)
                }
            }
            _ => return Err("save as .stl, .3mf or .obj".into()),
        };
        omo_core::files::save(&target, &bytes)?;
        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let folder = target
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        return Ok(Some(SavedParts {
            names: vec![name],
            folder,
            failed_holes: parts.failed,
        }));
    }
    omo_core::export::lay_out(&mut parts.pieces, rotation, false);
    let mut paths = Vec::with_capacity(parts.pieces.len());
    let mut names = Vec::with_capacity(parts.pieces.len());
    for (i, piece) in parts.pieces.iter().enumerate() {
        let path = free_path(&target, &format!("{stem} part {}", i + 1), ext);
        let mesh = mesh_of(piece);
        let bytes = match ext {
            "3mf" => omo_core::export::write_3mf(&mesh),
            "obj" => omo_core::export::write_obj(&mesh),
            _ => omo_core::export::write_stl(&mesh),
        };
        omo_core::files::save(&path, &bytes)?;
        names.push(
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string(),
        );
        paths.push(path);
    }
    state.indexer.group_when_indexed(stem, paths);
    Ok(Some(SavedParts {
        names,
        folder: target.display().to_string(),
        failed_holes: parts.failed,
    }))
}

/// `{name}.{ext}` in `dir`, or `{name} (2).{ext}` and on while that is taken.
fn free_path(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{name}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name} ({n}).{ext}"));
        n += 1;
    }
    path
}

#[tauri::command]
fn rescan_root(state: State<AppState>, root_id: i64) {
    state.indexer.scan_root(root_id);
}

#[tauri::command]
fn rescan(state: State<AppState>) {
    state.indexer.scan_all();
}

/// Serves binary data over `omo://localhost/...` (`http://omo.localhost/...` on Windows):
/// `thumb/{hash}` for thumbnails, `image/{name}` for group guide images,
/// `mesh/{file id}` for the viewer, `hollow/{file id}/{wall}/{sx}/{sy}/{sz}` for
/// the hollowing preview,
/// `segment/{file id}/{sensitivity}/{thickness|creases}/{loose|clean}` for the
/// segmentation preview, `segment-volumes/{file id}` (POST, labels in the body)
/// for the volumes of parts painted by hand, `split/{file id}` (POST, labels in
/// the body) for the caps that close the cuts between parts, `repair/{file id}`
/// for the check of shells, holes and bad triangles and `repair-fix/{file id}` for
/// the model repaired in the view, `cavities/{file id}` for the cavities the app
/// hollowed out of a model it saved, and `orient/{file id}/{sx}/{sy}/{sz}` and
/// `orient-map/{file id}/{sx}/{sy}/{sz}/{dx}/{dy}/{dz}` for the Orient action, and
/// `thickness/{file id}/{sx}/{sy}/{sz}` for the Thickness action, and `cut/{file id}`
/// (POST, the cut plan as JSON in the body) for the pieces of the Cut mode.
fn serve(app: &AppHandle, path: &str, body: &[u8]) -> Response<Vec<u8>> {
    let state = app.state::<AppState>();
    let response = if let Some(hash) = path.strip_prefix("/thumb/") {
        match state.thumbs.read(hash) {
            Some(data) => Response::builder()
                .header(header::CONTENT_TYPE, mime_type(&data))
                // Content-addressed: a given URL never changes.
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(data),
            None => status(StatusCode::NOT_FOUND, ""),
        }
    } else if let Some(name) = path.strip_prefix("/image/") {
        match state.images.read(name) {
            Some(data) => Response::builder()
                .header(header::CONTENT_TYPE, images::mime_type(name))
                // Named by content hash: a given URL never changes.
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(data),
            None => status(StatusCode::NOT_FOUND, ""),
        }
    } else if let Some(id) = path.strip_prefix("/mesh/") {
        mesh(&state, id)
    } else if let Some(params) = path.strip_prefix("/hollow/") {
        hollow(&state, params)
    } else if let Some(params) = path.strip_prefix("/segment/") {
        segment(&state, params)
    } else if let Some(id) = path.strip_prefix("/segment-volumes/") {
        segment_volumes(&state, id, body)
    } else if let Some(id) = path.strip_prefix("/split/") {
        split(&state, id, body)
    } else if let Some(id) = path.strip_prefix("/cut/") {
        cut_preview(&state, id, body)
    } else if let Some(id) = path.strip_prefix("/repair/") {
        repair(&state, id)
    } else if let Some(id) = path.strip_prefix("/repair-fix/") {
        repair_fix(&state, id)
    } else if let Some(id) = path.strip_prefix("/cavities/") {
        cavities(&state, id)
    } else if let Some(params) = path.strip_prefix("/thickness/") {
        thickness(&state, params)
    } else if let Some(params) = path.strip_prefix("/orient-map/") {
        orient_map(&state, params)
    } else if let Some(params) = path.strip_prefix("/orient/") {
        orient(&state, params)
    } else {
        status(StatusCode::NOT_FOUND, "")
    };
    let mut response = response.expect("static response parts are valid");
    // The page origin (dev server or tauri://) differs from this scheme.
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        header::HeaderValue::from_static("*"),
    );
    response
}

fn mesh(state: &AppState, id: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let Ok(id) = id.parse::<i64>() else {
        return status(StatusCode::NOT_FOUND, "");
    };
    // Hold the lock only for the lookup; parsing a large file takes a while.
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let encoded = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| wire::load(location.format, &data).map_err(|e| e.to_string()));
    match encoded {
        Ok(body) => Response::builder()
            .header(header::CONTENT_TYPE, "application/octet-stream")
            // Lets the viewer report download progress.
            .header(header::CONTENT_LENGTH, body.len())
            .header(header::CACHE_CONTROL, "no-store")
            .body(body),
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// The inner wall of a model hollowed with `wall` mm walls once scaled by `sx`,
/// `sy`, `sz`, in the file's coordinates. Volumes go in headers, in mm³, with each
/// cavity as `volume:triangles`, in the order of their triangles.
fn hollow(state: &AppState, params: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let parts: Vec<&str> = params.split('/').collect();
    let numbers: Option<Vec<f32>> = parts
        .get(1..)
        .map(|p| p.iter().filter_map(|n| n.parse().ok()).collect());
    let (Ok(id), Some([wall, sx, sy, sz])) = (parts[0].parse::<i64>(), numbers.as_deref()) else {
        return status(StatusCode::NOT_FOUND, "");
    };
    if !(0.1..=50.0).contains(wall) || [sx, sy, sz].iter().any(|s| !(0.01..=10.0).contains(*s)) {
        return status(StatusCode::BAD_REQUEST, "wall or scale out of range");
    }
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let hollowed = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, |m| {
                omo_core::hollow::hollow(m, *wall, [*sx, *sy, *sz])
            })
            .map_err(|e| e.to_string())
        });
    match hollowed {
        Ok(h) => {
            let body = wire::encode(&h.inner);
            let cavities: Vec<String> = h
                .cavities
                .iter()
                .map(|c| format!("{:.1}:{}", c.volume, c.triangles))
                .collect();
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, body.len())
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-volume", format!("{:.1}", h.volume))
                .header("x-cavity", format!("{:.1}", h.cavity))
                .header("x-cavities", cavities.join(","))
                // Lets the page read the volumes across origins.
                .header(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    "x-volume, x-cavity, x-cavities",
                )
                .body(body)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// The part of each triangle of a model, as little-endian `u16`s in the order of
/// `mesh/{file id}`, split with `sensitivity` from 0 to 1 by thickness or at the
/// surface's folds (`creases`), with one border per contact when `clean`. Each part
/// goes in the `x-parts` header as
/// `volume:triangles` (mm³, in the file's size), largest first.
fn segment(state: &AppState, params: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let parts: Vec<&str> = params.split('/').collect();
    let [id, sensitivity, mode, borders] = parts[..] else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let clean = match borders {
        "loose" => false,
        "clean" => true,
        _ => return status(StatusCode::NOT_FOUND, ""),
    };
    let creases = match mode {
        "thickness" => false,
        "creases" => true,
        _ => return status(StatusCode::NOT_FOUND, ""),
    };
    let (Ok(id), Ok(sensitivity)) = (id.parse::<i64>(), sensitivity.parse::<f32>()) else {
        return status(StatusCode::NOT_FOUND, "");
    };
    if !(0.0..=1.0).contains(&sensitivity) {
        return status(StatusCode::BAD_REQUEST, "sensitivity out of range");
    }
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let segments = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, |m| {
                omo_core::segment::segment(m, sensitivity, creases, clean)
            })
            .map_err(|e| e.to_string())
        });
    match segments {
        Ok(s) => {
            let body: Vec<u8> = s.labels.iter().flat_map(|l| l.to_le_bytes()).collect();
            let parts: Vec<String> = s
                .parts
                .iter()
                .map(|p| format!("{:.1}:{}", p.volume, p.triangles))
                .collect();
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, body.len())
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-parts", parts.join(","))
                // Lets the page read the parts across origins.
                .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "x-parts")
                .body(body)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// Volumes of the parts of a model painted by hand: the body holds one little-endian
/// `u16` part per triangle, as `segment/...` gives them. Answers the volumes in mm³
/// (in the file's size) as text, `v0,v1,...`, indexed by part.
fn segment_volumes(state: &AppState, id: &str, body: &[u8]) -> tauri::http::Result<Response<Vec<u8>>> {
    let Ok(id) = id.parse::<i64>() else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let labels: Vec<u16> = body
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let volumes = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, |m| {
                omo_core::segment::part_volumes(m, &labels)
            })
            .map_err(|e| e.to_string())
        });
    match volumes {
        Ok(v) => {
            let text: Vec<String> = v.iter().map(|v| format!("{v:.1}")).collect();
            Response::builder()
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .header(header::CACHE_CONTROL, "no-store")
                .body(text.join(",").into_bytes())
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// The pieces of a model cut by the plan in the body (`CutPlan`, JSON as plain
/// text), with the viewer's changes made. Answers, little-endian: a `u32` count of
/// pieces, then for each a `u32` triangle count and 9 `f32` per triangle (mm, in the
/// file's coordinates). What each cut did goes in `x-cuts` as
/// `faces:connectors:shrunk:skipped`, the volume of each piece (mm³, as scaled) in
/// `x-volumes` and the holes that could not be cut in `x-holes`.
fn cut_preview(state: &AppState, id: &str, body: &[u8]) -> tauri::http::Result<Response<Vec<u8>>> {
    let Ok(id) = id.parse::<i64>() else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let plan: CutPlan = match serde_json::from_slice(body) {
        Ok(plan) => plan,
        Err(e) => return status(StatusCode::BAD_REQUEST, &format!("bad cut plan: {e}")),
    };
    let scale = plan.edits.scale;
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    match plan.parts(&location) {
        Ok(parts) => {
            let mirrored = scale.iter().filter(|&&s| s < 0.0).count() % 2 == 1;
            let floats: usize = parts.pieces.iter().map(|p| p.len() * 9).sum();
            let mut out = Vec::with_capacity(4 + parts.pieces.len() * 4 + floats * 4);
            out.extend_from_slice(&(parts.pieces.len() as u32).to_le_bytes());
            for piece in &parts.pieces {
                out.extend_from_slice(&(piece.len() as u32).to_le_bytes());
                for t in piece {
                    let mut t = *t;
                    // Back in the file's coordinates, as the viewer shows the model.
                    if mirrored {
                        t.swap(1, 2);
                    }
                    for v in t {
                        for a in 0..3 {
                            out.extend_from_slice(&(v[a] / scale[a]).to_le_bytes());
                        }
                    }
                }
            }
            let cuts: Vec<String> = parts
                .cuts
                .iter()
                .map(|c| format!("{}:{}:{}:{}", c.faces, c.connectors, c.shrunk, c.skipped))
                .collect();
            let volumes: Vec<String> = parts
                .pieces
                .iter()
                .map(|p| format!("{:.1}", omo_core::cut::volume(p)))
                .collect();
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, out.len())
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-cuts", cuts.join(","))
                .header("x-volumes", volumes.join(","))
                .header("x-holes", parts.failed)
                // Lets the page read them across origins.
                .header(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    "x-cuts, x-volumes, x-holes",
                )
                .body(out)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// Caps closing the cuts between the parts of a model, labelled as in the body (one
/// little-endian `u16` per triangle). Answers, little-endian: a `u32` count of
/// triangles relabelled (0, or every triangle when some cut was moved onto a plane)
/// and that many `u16` parts (`0xffff` for triangles cut through), padded to 4
/// bytes; then a `u32` count of parts with extra triangles and for each its `u16`
/// part, two padding bytes, a `u32` triangle count and 9 `f32` per triangle (caps
/// and pieces of the triangles cut through, mm, in the file's coordinates). Pairs of
/// parts whose cut could not be closed go in the `x-open` header as `a-b,c-d`;
/// `x-moved` and `x-curved` count the cuts moved onto a plane and capped as they bend.
fn split(state: &AppState, id: &str, body: &[u8]) -> tauri::http::Result<Response<Vec<u8>>> {
    let Ok(id) = id.parse::<i64>() else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let labels: Vec<u16> = body
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let caps = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, |m| omo_core::split::caps(m, &labels))
                .map_err(|e| e.to_string())
        });
    match caps {
        Ok(caps) => {
            let labels = caps.labels.as_deref().unwrap_or(&[]);
            let mut out = (labels.len() as u32).to_le_bytes().to_vec();
            for l in labels {
                out.extend_from_slice(&l.to_le_bytes());
            }
            if labels.len() % 2 == 1 {
                out.extend_from_slice(&[0, 0]);
            }
            out.extend_from_slice(&(caps.caps.len() as u32).to_le_bytes());
            for (part, positions) in &caps.caps {
                out.extend_from_slice(&part.to_le_bytes());
                out.extend_from_slice(&[0, 0]);
                out.extend_from_slice(&((positions.len() / 9) as u32).to_le_bytes());
                for c in positions {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            let open: Vec<String> = caps.open.iter().map(|(a, b)| format!("{a}-{b}")).collect();
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, out.len())
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-open", open.join(","))
                .header("x-moved", caps.moved)
                .header("x-curved", caps.curved)
                // Lets the page read them across origins.
                .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "x-open, x-moved, x-curved")
                .body(out)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// Shells listed by `repair/...`: a model in dust has thousands, and headers stay small.
const SHELLS_LISTED: usize = 500;

/// What a slicer would warn about in a model, in the order of `mesh/{file id}`.
/// Answers, little-endian: the `u16` shell of each triangle, padded to 4 bytes; a
/// `u8` of flags per triangle (1 degenerate, 2 duplicate, 4 flipped), padded to 4
/// bytes; then the open edges and the edges shared by more than two triangles, 6
/// `f32` each (mm, in the file's coordinates), as many as `x-edges` says
/// (`open,non-manifold`). Each shell goes in `x-shells` as
/// `triangles:volume:open edges:marks`, largest first and at most `SHELLS_LISTED`,
/// the marks `i` inside another shell, `c` crossing one and `v` inside out;
/// `x-counts` gives `shells,holes,flipped,degenerate,duplicate`.
fn repair(state: &AppState, id: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let Ok(id) = id.parse::<i64>() else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let report = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, omo_core::repair::check).map_err(|e| e.to_string())
        });
    match report {
        Ok(r) => {
            let mut out: Vec<u8> = r.labels.iter().flat_map(|l| l.to_le_bytes()).collect();
            out.resize(out.len().next_multiple_of(4), 0);
            out.extend_from_slice(&r.flags);
            out.resize(out.len().next_multiple_of(4), 0);
            for c in r.open.iter().chain(&r.non_manifold) {
                out.extend_from_slice(&c.to_le_bytes());
            }
            let shells: Vec<String> = r
                .shells
                .iter()
                .take(SHELLS_LISTED)
                .map(|s| {
                    let marks: String = [(s.inside, 'i'), (s.crossing, 'c'), (s.inverted, 'v')]
                        .iter()
                        .filter(|m| m.0)
                        .map(|m| m.1)
                        .collect();
                    format!("{}:{:.4}:{}:{marks}", s.triangles, s.volume, s.open_edges)
                })
                .collect();
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, out.len())
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-shells", shells.join(","))
                .header(
                    "x-edges",
                    format!("{},{}", r.open.len() / 6, r.non_manifold.len() / 6),
                )
                .header(
                    "x-counts",
                    format!(
                        "{},{},{},{},{}",
                        r.shells.len(),
                        r.holes,
                        r.flipped,
                        r.degenerate,
                        r.duplicate
                    ),
                )
                // Lets the page read them across origins.
                .header(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    "x-shells, x-edges, x-counts",
                )
                .body(out)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// Orientations surveyed for the Orient action.
const ORIENTATIONS: usize = 512;

/// The model at `id` scaled by the factors in `params` (after the id), and the
/// numbers that follow them.
fn model_and_numbers(params: &str, numbers: usize) -> Option<(i64, [f32; 3], Vec<f64>)> {
    let parts: Vec<&str> = params.split('/').collect();
    if parts.len() != 4 + numbers {
        return None;
    }
    let id = parts[0].parse().ok()?;
    let scale = [1, 2, 3].map(|i| parts[i].parse::<f32>().ok());
    let scale = [scale[0]?, scale[1]?, scale[2]?];
    let rest = parts[4..]
        .iter()
        .map(|p| p.parse().ok())
        .collect::<Option<Vec<f64>>>()?;
    Some((id, scale, rest))
}

/// How printing would go with each of `ORIENTATIONS` directions of the model (at the
/// scale on screen) facing the plate (`omo_core::orient::survey`): little-endian
/// `f32`s, 8 per direction, the direction (x, y, z, in the scaled model's frame) and
/// its overhang share, islands, cups (mm³), flat share and height (mm).
fn orient(state: &AppState, params: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let Some((id, scale, _)) = model_and_numbers(params, 0) else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let survey = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, |m| {
                omo_core::orient::survey(m, scale, ORIENTATIONS)
            })
            .map_err(|e| e.to_string())
        });
    match survey {
        Ok(all) => {
            let mut body = Vec::with_capacity(all.len() * 32);
            for (d, p) in &all {
                for v in [
                    d[0],
                    d[1],
                    d[2],
                    p.overhang,
                    p.islands as f64,
                    p.cups,
                    p.flat,
                    p.height,
                ] {
                    body.extend_from_slice(&(v as f32).to_le_bytes());
                }
            }
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, body.len())
                .header(header::CACHE_CONTROL, "no-store")
                .body(body)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// How printing would go with one direction of the model facing the plate, and
/// each triangle's mark (`omo_core::orient::map`): a byte per triangle in the order
/// of `mesh/{file id}`; the parts in `x-parts` as
/// `overhang,islands,cups,flat,height`.
fn orient_map(state: &AppState, params: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let Some((id, scale, down)) = model_and_numbers(params, 3) else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let down = [down[0], down[1], down[2]];
    let mapped = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, |m| omo_core::orient::map(m, scale, down))
                .map_err(|e| e.to_string())
        });
    match mapped {
        Ok((p, marks)) => Response::builder()
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, marks.len())
            .header(header::CACHE_CONTROL, "no-store")
            .header(
                "x-parts",
                format!("{},{},{},{},{}", p.overhang, p.islands, p.cups, p.flat, p.height),
            )
            // Lets the page read them across origins.
            .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "x-parts")
            .body(marks),
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// The wall under each triangle of the model at the scale on screen
/// (`omo_core::thickness`): a little-endian `f32` per triangle in the order of
/// `mesh/{file id}`, in mm, NaN where none was found.
fn thickness(state: &AppState, params: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let Some((id, scale, _)) = model_and_numbers(params, 0) else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let walls = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, |m| {
                omo_core::thickness::thickness(m, scale)
            })
            .map_err(|e| e.to_string())
        });
    match walls {
        Ok(walls) => {
            let body: Vec<u8> = walls.iter().flat_map(|w| w.to_le_bytes()).collect();
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, body.len())
                .header(header::CACHE_CONTROL, "no-store")
                .body(body)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

/// The cavities the app hollowed out of a model when it saved it, from the notes
/// beside it (`omo_core::sidecar`), if they still belong to the model. Each goes in
/// `x-cavities` as `volume:start:count` (mm³; a run of triangles in the order of
/// `mesh/{file id}`), largest first, and the wall thickness in `x-wall`; the body is
/// empty. No notes, no cavities.
fn cavities(state: &AppState, id: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let Ok(id) = id.parse::<i64>() else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    // Models inside archives are never saved by the app.
    let notes = if location.entry.is_none() {
        std::fs::read_to_string(omo_core::sidecar::path_for(&location.path))
            .ok()
            .and_then(|text| {
                let data = location.read().ok()?;
                omo_core::sidecar::read(&text, &data)
            })
    } else {
        None
    }
    .unwrap_or_default();
    let list: Vec<String> = notes
        .cavities
        .iter()
        .map(|c| format!("{:.1}:{}:{}", c.volume, c.start, c.count))
        .collect();
    Response::builder()
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-cavities", list.join(","))
        .header("x-wall", notes.wall.map(|w| w.to_string()).unwrap_or_default())
        // Lets the page read them across origins.
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "x-cavities, x-wall")
        .body(Vec::new())
}

/// The model repaired for the view (`omo_core::repair::fix`), as `mesh/{file id}`
/// sends models. `x-fixed` tells what was done
/// (`shells removed,triangles removed,triangles turned,holes closed`) and `x-after`
/// what is left (`shells,holes,non-manifold edges,flipped,degenerate,duplicate`).
fn repair_fix(state: &AppState, id: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    let Ok(id) = id.parse::<i64>() else {
        return status(StatusCode::NOT_FOUND, "");
    };
    let location = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.file_location(id).ok().flatten());
    let Some(location) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let fixed = location
        .read()
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| {
            wire::with_model(location.format, &data, omo_core::repair::fix).map_err(|e| e.to_string())
        });
    match fixed {
        Ok((mesh, fixes, after)) => {
            let body = wire::encode(&mesh);
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_LENGTH, body.len())
                .header(header::CACHE_CONTROL, "no-store")
                .header(
                    "x-fixed",
                    format!(
                        "{},{},{},{}",
                        fixes.shells, fixes.triangles, fixes.flipped, fixes.holes
                    ),
                )
                .header(
                    "x-after",
                    format!(
                        "{},{},{},{},{},{}",
                        after.shells.len(),
                        after.holes,
                        after.non_manifold.len() / 6,
                        after.flipped,
                        after.degenerate,
                        after.duplicate
                    ),
                )
                // Lets the page read them across origins.
                .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "x-fixed, x-after")
                .body(body)
        }
        Err(msg) => status(StatusCode::UNPROCESSABLE_ENTITY, &msg),
    }
}

fn status(code: StatusCode, msg: &str) -> tauri::http::Result<Response<Vec<u8>>> {
    Response::builder()
        .status(code)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(msg.as_bytes().to_vec())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("omo", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            let body = request.into_body();
            tauri::async_runtime::spawn_blocking(move || responder.respond(serve(&app, &path, &body)));
        })
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db_path = data_dir.join("index.sqlite");
            let thumbs = ThumbCache::new(&data_dir.join("thumbs"))?;
            let images = ImageStore::new(&data_dir.join("images"))?;
            // Copies taken out of archives are only needed while a program has them open.
            let extracted = data_dir.join("extracted");
            let _ = std::fs::remove_dir_all(&extracted);
            let events = Arc::new(TauriEvents(app.handle().clone()));
            let indexer = Indexer::start(&db_path, thumbs.clone(), events)?;
            app.manage(AppState {
                db: Mutex::new(Db::open(&db_path)?),
                indexer,
                thumbs,
                images,
                extracted,
            });
            // Images of groups dissolved or models dropped since the last run.
            let _ = app.state::<AppState>().sweep_images();
            Ok(())
        })
        .on_window_event(|window, event| {
            // Catch changes the watcher may have missed (network or external drives).
            if let WindowEvent::Focused(true) = event
                && let Some(state) = window.try_state::<AppState>()
            {
                state.indexer.scan_all_if_stale();
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_roots,
            add_root,
            remove_root,
            folder_tree,
            query_models,
            rescan,
            rescan_root,
            open_model,
            reveal_model,
            list_apps,
            add_app,
            remove_app,
            open_with,
            reveal_folder,
            rename_model,
            trash_models,
            save_model,
            save_parts,
            format_counts,
            list_tags,
            folder_tag_targets,
            create_tag,
            rename_tag,
            delete_tag,
            set_tags,
            set_favorite,
            favorite_count,
            duplicate_stats,
            list_groups,
            create_group,
            add_to_group,
            remove_from_group,
            rename_group,
            delete_group,
            group_suggestions,
            group_tag_targets,
            add_group_images,
            remove_group_image,
            add_model_images,
            remove_model_image
        ])
        .run(tauri::generate_context!())
        .expect("error while running Open Mesh Organizer");
}
