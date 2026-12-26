//! The Slate window: one instance, one sidecar, one IPC surface.
//!
//! Everything that can be tested without a display lives in `slate-shell` and
//! `slate-engine`. This crate wires those to a window and exposes four commands to the
//! front end. The engine token never crosses the IPC boundary: the front end asks for
//! health and predictions, and Rust holds the client.

#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use slate_engine::{Engine, EngineError, Health, Prediction};
use slate_shell::{InstanceGuard, ProbeReply, ScanReply, ShellError, Sidecar};
use tauri::{Manager, State};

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

/// `GET /health` through the shell's client.
#[tauri::command]
fn health(shell: State<'_, Arc<Shell>>) -> Result<Health, CommandError> {
    let guard = shell
        .engine
        .lock()
        .map_err(|_| CommandError {
            kind: "internal",
            message: "the engine lock is poisoned".to_string(),
        })?;
    let engine = guard.as_ref().ok_or(CommandError {
        kind: "not_ready",
        message: "the engine is still starting".to_string(),
    })?;
    engine.health().map_err(Into::into)
}

/// `POST /predict` through the shell's client.
#[tauri::command]
fn predict(
    shell: State<'_, Arc<Shell>>,
    texts: Vec<String>,
    top_k: Option<u32>,
) -> Result<PredictReply, CommandError> {
    let guard = shell
        .engine
        .lock()
        .map_err(|_| CommandError {
            kind: "internal",
            message: "the engine lock is poisoned".to_string(),
        })?;
    let engine = guard.as_ref().ok_or(CommandError {
        kind: "not_ready",
        message: "the engine is still starting".to_string(),
    })?;
    engine
        .predict(&texts, top_k)
        .map(|predictions| PredictReply {
            schema_version: slate_engine::SCHEMA_VERSION,
            predictions,
        })
        .map_err(Into::into)
}

/// Walk a folder for audio files.
///
/// `recursive` is the walk's depth cap: `false` reports every subfolder as skipped so the
/// queue can show what a non-recursive scan left out.
#[tauri::command]
fn scan_folder(root: String, recursive: bool) -> Result<ScanReply, CommandError> {
    slate_shell::scan_folder(&root, recursive).map_err(Into::into)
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
            scan_folder,
            probe_file
        ])
        .run(tauri::generate_context!())
        .expect("the Slate window failed to start");
}
