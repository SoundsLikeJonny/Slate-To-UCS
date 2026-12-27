//! Desktop shell logic that does not need a window.
//!
//! The Tauri binary in `apps/desktop/src-tauri` is deliberately thin: it owns the
//! window, the menu and the IPC surface, and calls into this crate for everything
//! that can be tested without a display. That split is why this crate is a workspace
//! member and the Tauri binary is not — `cargo test --workspace` stays fast and needs
//! no WebView.
//!
//! These pieces live here:
//!
//! - [`scan_folder`]: walks a folder for audio files and returns a [`ScanReply`] the queue
//!   shows, including what the walk skipped and what it could not read.
//! - [`probe_file`]: reads a container header for the stream parameters a take reports.
//! - [`picked_path`]: turns a dialog result into the string the front end receives.
//! - [`parse_slates`], [`taxonomy_search`] and [`taxonomy_entry`]: the engine calls that need
//!   the token, which stays in Rust.
//! - [`InstanceGuard`]: one window per user, enforced with an OS file lock rather than
//!   a pid file, so a crashed process cannot leave a stale lock behind.
//! - [`Sidecar`]: where the bundled `ttucs` tree lives and how to start it offline.
//!
//! ```
//! use slate_shell::Sidecar;
//!
//! let sidecar = Sidecar::new("C:/Program Files/Slate/resources/ttucs");
//! assert!(sidecar.binary().ends_with("ttucs.exe") || sidecar.binary().ends_with("ttucs"));
//! ```

#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod error;
mod instance;
mod parse;
mod pick;
mod probe;
mod scan;
mod sidecar;
mod taxonomy;

#[cfg(test)]
pub(crate) mod stub;

pub use error::ShellError;
pub use instance::InstanceGuard;
pub use parse::parse_slates;
pub use pick::picked_path;
pub use probe::{probe_file, ProbeReply, ProbeSource, PROBE_HEADER_BYTES};
pub use scan::{scan_folder, ScanReply, ScannedFile, SkippedPath, UnreadablePath};
pub use sidecar::{default_root, default_timeouts, Sidecar, OFFLINE_ENV};
pub use taxonomy::{taxonomy_entry, taxonomy_search};
