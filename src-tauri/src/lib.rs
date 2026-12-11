//! Thin Tauri shell: wires the core indexer to commands, events and the `omo://`
//! protocol. All logic lives in `omo-core`.

use std::path::Path;
use std::sync::{Arc, Mutex};

use omo_core::db::{Db, FolderNode, ModelPage, ModelQuery, Root, Tag, TagTarget};
use omo_core::mesh::wire;
use omo_core::scan::indexer::{Events, Indexer};
use omo_core::thumbs::{ThumbCache, mime_type};
use serde::Serialize;
use tauri::http::{Response, StatusCode, header};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

struct AppState {
    /// Connection for commands; the indexer owns its own writer.
    db: Mutex<Db>,
    indexer: Indexer,
    thumbs: ThumbCache,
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

#[tauri::command]
fn rescan(state: State<AppState>) {
    state.indexer.scan_all();
}

/// Serves binary data over `omo://localhost/...` (`http://omo.localhost/...` on Windows):
/// `thumb/{hash}` for thumbnails and `mesh/{file id}` for the viewer.
fn serve(app: &AppHandle, path: &str) -> Response<Vec<u8>> {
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
    } else if let Some(id) = path.strip_prefix("/mesh/") {
        mesh(&state, id)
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
    let Some((path, format)) = location else {
        return status(StatusCode::NOT_FOUND, "model not found");
    };
    let encoded = std::fs::read(&path)
        .map_err(|e| format!("cannot read file: {e}"))
        .and_then(|data| wire::load(format, &data).map_err(|e| e.to_string()));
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
            tauri::async_runtime::spawn_blocking(move || responder.respond(serve(&app, &path)));
        })
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db_path = data_dir.join("index.sqlite");
            let thumbs = ThumbCache::new(&data_dir.join("thumbs"))?;
            let events = Arc::new(TauriEvents(app.handle().clone()));
            let indexer = Indexer::start(&db_path, thumbs.clone(), events)?;
            app.manage(AppState {
                db: Mutex::new(Db::open(&db_path)?),
                indexer,
                thumbs,
            });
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
            list_tags,
            folder_tag_targets,
            create_tag,
            rename_tag,
            delete_tag,
            set_tags
        ])
        .run(tauri::generate_context!())
        .expect("error while running Open Mesh Organizer");
}
