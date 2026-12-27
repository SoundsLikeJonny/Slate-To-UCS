//! The Slate window: one instance, one sidecar, one IPC surface.
//!
//! Everything that can be tested without a display lives in `slate-shell` and
//! `slate-engine`. This crate wires those to a window and exposes sixteen commands to the
//! front end. The engine token never crosses the IPC boundary: the front end asks for
//! health, predictions, parsed slates and taxonomy entries, and Rust holds the client.

#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use slate_engine::{Engine, EngineError, Health, Prediction, SlateFields, TaxonomyEntry};
use slate_shell::{
    InstanceGuard, ProbeReply, RenameApplyReply, RenamePlanReply, RenameRequestInput,
    RenameUndoReply, ScanReply, ShellError, ShutdownReply, Sidecar, Transcript,
};
use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;

/// The engine handle the window shares between commands.
///
/// `None` until the sidecar is up, so a command that arrives before startup reports a
/// clear "not ready" instead of blocking the UI thread.
#[derive(Default)]
struct Shell {
    engine: Mutex<Option<Engine>>,
}

/// The error shape the front end receives.
#[derive(Debug, serde::Serialize)]
struct CommandError {
    kind: &'static str,
    message: String,
}

impl From<EngineError> for CommandError {
    fn from(error: EngineError) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}

impl From<ShellError> for CommandError {
    fn from(error: ShellError) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}

/// The `/predict` envelope the front end validates.
#[derive(Debug, serde::Serialize)]
struct PredictReply {
    schema_version: u32,
    predictions: Vec<Prediction>,
}

/// The `/parse` envelope the front end validates.
#[derive(Debug, serde::Serialize)]
struct ParseReply {
    schema_version: u32,
    slates: Vec<SlateFields>,
}

/// The `/taxonomy/search` envelope the front end validates.
#[derive(Debug, serde::Serialize)]
struct TaxonomySearchReply {
    schema_version: u32,
    entries: Vec<TaxonomyEntry>,
}

/// The `/taxonomy/{cat_id}` envelope the front end validates.
#[derive(Debug, serde::Serialize)]
struct TaxonomyEntryReply {
    schema_version: u32,
    entry: TaxonomyEntry,
}

/// Run `f` against the engine, or report why it is not available.
///
/// The lock is held for the length of `f`, so two commands cannot interleave their requests
/// on one client. A poisoned lock is reported rather than unwrapped, because a panic in one
/// command must not take the window down.
fn with_engine<T>(
    shell: &State<'_, Arc<Shell>>,
    f: impl FnOnce(&Engine) -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    let guard = shell.engine.lock().map_err(|_| CommandError {
        kind: "internal",
        message: "the engine lock is poisoned".to_string(),
    })?;
    let engine = guard.as_ref().ok_or(CommandError {
        kind: "not_ready",
        message: "the engine is still starting".to_string(),
    })?;
    f(engine)
}

/// `GET /health` through the shell's client.
#[tauri::command]
fn health(shell: State<'_, Arc<Shell>>) -> Result<Health, CommandError> {
    with_engine(&shell, |engine| engine.health().map_err(Into::into))
}

/// `POST /predict` through the shell's client.
#[tauri::command]
fn predict(
    shell: State<'_, Arc<Shell>>,
    texts: Vec<String>,
    top_k: Option<u32>,
) -> Result<PredictReply, CommandError> {
    with_engine(&shell, |engine| {
        engine
            .predict(&texts, top_k)
            .map(|predictions| PredictReply {
                schema_version: slate_engine::SCHEMA_VERSION,
                predictions,
            })
            .map_err(Into::into)
    })
}

/// `POST /parse` through the shell's client.
#[tauri::command]
fn parse(shell: State<'_, Arc<Shell>>, texts: Vec<String>) -> Result<ParseReply, CommandError> {
    with_engine(&shell, |engine| {
        slate_shell::parse_slates(engine.client(), &texts)
            .map(|slates| ParseReply {
                schema_version: slate_engine::SCHEMA_VERSION,
                slates,
            })
            .map_err(Into::into)
    })
}

/// `GET /taxonomy/search` through the shell's client.
#[tauri::command]
fn taxonomy_search(
    shell: State<'_, Arc<Shell>>,
    query: String,
    limit: usize,
) -> Result<TaxonomySearchReply, CommandError> {
    with_engine(&shell, |engine| {
        slate_shell::taxonomy_search(engine.client(), &query, limit)
            .map(|entries| TaxonomySearchReply {
                schema_version: slate_engine::SCHEMA_VERSION,
                entries,
            })
            .map_err(Into::into)
    })
}

/// `GET /taxonomy/{cat_id}` through the shell's client.
#[tauri::command]
fn taxonomy_entry(
    shell: State<'_, Arc<Shell>>,
    cat_id: String,
) -> Result<TaxonomyEntryReply, CommandError> {
    with_engine(&shell, |engine| {
        slate_shell::taxonomy_entry(engine.client(), &cat_id)
            .map(|entry| TaxonomyEntryReply {
                schema_version: slate_engine::SCHEMA_VERSION,
                entry,
            })
            .map_err(Into::into)
    })
}

/// `POST /shutdown` through the shell's client.
#[tauri::command]
fn shutdown(shell: State<'_, Arc<Shell>>) -> Result<ShutdownReply, CommandError> {
    with_engine(&shell, |engine| {
        slate_shell::shutdown(engine.client()).map_err(Into::into)
    })
}

/// Pick a folder with the system dialog.
///
/// Returns `None` when the recordist cancels, which is not an error. The command is `async`
/// because a blocking dialog must not run on the window's main thread.
#[tauri::command]
async fn pick_folder(app: tauri::AppHandle) -> Result<Option<String>, CommandError> {
    let selected = app.dialog().file().blocking_pick_folder();
    Ok(slate_shell::picked_path(
        selected.and_then(|file| file.into_path().ok()),
    ))
}

/// Pick a single file with the system dialog.
///
/// Returns `None` when the recordist cancels, which is not an error.
#[tauri::command]
async fn pick_file(app: tauri::AppHandle) -> Result<Option<String>, CommandError> {
    let selected = app.dialog().file().blocking_pick_file();
    Ok(slate_shell::picked_path(
        selected.and_then(|file| file.into_path().ok()),
    ))
}

/// Walk a folder for audio files.
///
/// `recursive` is the walk's depth cap: `false` reports every subfolder as skipped so the
/// queue can show what a non-recursive scan left out.
#[tauri::command]
fn scan_folder(root: String, recursive: bool) -> Result<ScanReply, CommandError> {
    slate_shell::scan_folder(&root, recursive).map_err(Into::into)
}

/// Transcribe one audio file with whisper.
///
/// The prepared WAV goes to the OS temporary directory and is removed before the command
/// returns, so a cancel or a failure leaves nothing behind. The command is `async` because
/// a transcription takes seconds and must not block the window's main thread.
#[tauri::command]
async fn transcribe(path: String) -> Result<Transcript, CommandError> {
    let scratch = std::env::temp_dir();
    slate_shell::transcribe_file(std::path::Path::new(&path), &scratch).map_err(Into::into)
}

/// Cancel a transcription that is in flight for `path`.
///
/// Returns `false` when no run is in flight, which is not an error: the run may have
/// finished between the recordist's click and this call. The transcribing thread kills and
/// reaps whisper on its next poll, so this returns without waiting for it.
#[tauri::command]
fn cancel_transcribe(path: String) -> bool {
    slate_shell::cancel_transcribe(std::path::Path::new(&path))
}

/// Plan a set of renames without touching a file.
#[tauri::command]
fn rename_plan(
    directory: String,
    requests: Vec<RenameRequestInput>,
    allow_subfolders: Option<bool>,
) -> Result<RenamePlanReply, CommandError> {
    slate_shell::rename_plan(&directory, &requests, allow_subfolders.unwrap_or(false))
        .map_err(Into::into)
}

/// Apply a rename plan, writing a journal first.
#[tauri::command]
fn rename_apply(
    directory: String,
    requests: Vec<RenameRequestInput>,
    created: String,
    allow_subfolders: Option<bool>,
) -> Result<RenameApplyReply, CommandError> {
    slate_shell::rename_apply(
        &directory,
        &requests,
        &created,
        allow_subfolders.unwrap_or(false),
    )
    .map_err(Into::into)
}

/// Undo a journal written by `rename_apply`.
#[tauri::command]
fn rename_undo(journal: String) -> Result<RenameUndoReply, CommandError> {
    slate_shell::rename_undo(&journal).map_err(Into::into)
}

/// Write the CSV or JSONL the front end rendered to a path the save dialog returned.
#[tauri::command]
fn export_write(path: String, contents: String) -> Result<usize, CommandError> {
    slate_shell::write_export(&path, &contents).map_err(Into::into)
}

/// Describe an audio file from its container header.
///
/// The audio payload is never read, so a large take costs the same as a small one.
#[tauri::command]
fn probe_file(path: String) -> Result<ProbeReply, CommandError> {
    slate_shell::probe_file(&path).map_err(Into::into)
}

/// Start the sidecar and store the handle.
///
/// Called from `setup` rather than from the front end so a slow first run cannot be
/// interrupted by a page reload.
fn start_engine(shell: &Shell, sidecar: &Sidecar, endpoint: PathBuf) {
    match sidecar.spawn(endpoint) {
        Ok(engine) => {
            if let Ok(mut guard) = shell.engine.lock() {
                *guard = Some(engine);
            }
        }
        Err(error) => {
            eprintln!("slate: the engine did not start: {error}");
        }
    }
}

/// The sidecar tree in the source checkout, for `tauri dev`.
///
/// `tauri dev` does not copy `bundle.resources` into `target/debug`, so without this a
/// debug build opens with the engine permanently unavailable.
#[cfg(debug_assertions)]
fn dev_sidecar_root() -> Option<PathBuf> {
    Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../resources/ttucs"))
}

/// A release build ships the tree as a resource, so there is no source tree to fall back to.
#[cfg(not(debug_assertions))]
fn dev_sidecar_root() -> Option<PathBuf> {
    None
}

/// Build and run the window.
///
/// # Panics
///
/// Panics when Tauri cannot create the window, which is unrecoverable for a GUI app.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let lock = app
                .path()
                .app_config_dir()
                .map(|dir| dir.join("instance.lock"))
                .unwrap_or_else(|_| PathBuf::from("instance.lock"));
            match InstanceGuard::acquire(&lock) {
                Ok(Some(guard)) => {
                    app.manage(guard);
                }
                Ok(None) => {
                    eprintln!("slate: another window is already open");
                    std::process::exit(0);
                }
                Err(error) => eprintln!("slate: the instance lock failed: {error}"),
            }

            let shell = Arc::new(Shell::default());
            app.manage(Arc::clone(&shell));

            let bundled = app
                .path()
                .resource_dir()
                .map(|dir| dir.join(slate_shell::default_root()))
                .unwrap_or_else(|_| slate_shell::default_root());
            let endpoint = slate_engine::default_endpoint_path();
            let sidecar = Sidecar::resolve(bundled, dev_sidecar_root());
            std::thread::spawn(move || start_engine(&shell, &sidecar, endpoint));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            health,
            predict,
            parse,
            taxonomy_search,
            taxonomy_entry,
            shutdown,
            pick_folder,
            pick_file,
            scan_folder,
            probe_file,
            transcribe,
            cancel_transcribe,
            rename_plan,
            rename_apply,
            rename_undo,
            export_write
        ])
        .run(tauri::generate_context!())
        .expect("the Slate window failed to start");
}
