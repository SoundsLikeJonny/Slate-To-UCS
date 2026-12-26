//! Folder scanning for the review queue.

use std::path::{Path, PathBuf};

use serde::Serialize;
use slate_audio::{scan, ScanOptions, SkipReason};

use crate::ShellError;

/// One audio file the walk found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScannedFile {
    /// The file's path.
    pub path: PathBuf,
    /// The file name, which the queue row shows.
    pub name: String,
}

/// A path the walk skipped, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkippedPath {
    /// The path that was skipped.
    pub path: PathBuf,
    /// The skip reason as a stable identifier.
    pub reason: &'static str,
}

/// A directory the walk could not list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnreadablePath {
    /// The directory.
    pub path: PathBuf,
    /// The operating system's message, kept verbatim.
    pub message: String,
}

/// What a folder scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScanReply {
    /// The folder that was walked.
    pub root: PathBuf,
    /// The audio files, sorted by path.
    pub files: Vec<ScannedFile>,
    /// The paths that were skipped, sorted by path.
    pub skipped: Vec<SkippedPath>,
    /// The directories that could not be listed, sorted by path.
    pub unreadable: Vec<UnreadablePath>,
}

/// Walk a folder for audio files.
///
/// `recursive` maps to the walk's depth cap: `false` returns the files directly in `root`
/// and reports every subfolder as skipped, so the UI can show what a non-recursive scan
/// left out instead of silently returning fewer files.
///
/// # Errors
///
/// Returns [`ShellError::Audio`] when `root` is missing or is not a directory.
pub fn scan_folder(root: impl AsRef<Path>, recursive: bool) -> Result<ScanReply, ShellError> {
    let root = root.as_ref();
    let options = if recursive {
        ScanOptions::new()
    } else {
        ScanOptions::new().with_max_depth(0)
    };
    let report = scan(root, &options)?;
    Ok(ScanReply {
        root: root.to_path_buf(),
        files: report
            .files()
            .iter()
            .map(|path| ScannedFile {
                path: path.clone(),
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            })
            .collect(),
        skipped: report
            .skipped()
            .iter()
            .map(|entry| SkippedPath {
                path: entry.path.clone(),
                reason: skip_reason(entry.reason),
            })
            .collect(),
        unreadable: report
            .unreadable()
            .iter()
            .map(|entry| UnreadablePath {
                path: entry.path.clone(),
                message: entry.message.clone(),
            })
            .collect(),
    })
}

/// The stable identifier for a skip reason, so the UI never matches on a debug string.
fn skip_reason(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::Hidden => "hidden",
        SkipReason::Symlink => "symlink",
        SkipReason::SymlinkLoop => "symlink_loop",
        SkipReason::DepthLimit => "depth_limit",
        SkipReason::Extension => "extension",
        SkipReason::MagicBytes => "magic_bytes",
        SkipReason::Unreadable => "unreadable",
        SkipReason::NotAFile => "not_a_file",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShellError;

    /// The twelve bytes `has_audio_magic` reads, so a fixture needs no real audio payload.
    fn wav_bytes() -> Vec<u8> {
        let mut bytes = b"RIFF\x00\x00\x00\x00WAVE".to_vec();
        bytes.extend_from_slice(&[0_u8; 4]);
        bytes
    }

    #[test]
    fn finds_audio_files_in_a_folder() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("take.wav"), wav_bytes()).expect("write");

        let reply = scan_folder(dir.path(), true).expect("scan");

        assert_eq!(reply.files.len(), 1);
        assert_eq!(reply.files[0].name, "take.wav");
        assert_eq!(reply.root, dir.path());
    }

    #[test]
    fn an_empty_folder_produces_an_empty_reply() {
        let dir = tempfile::tempdir().expect("temp dir");

        let reply = scan_folder(dir.path(), true).expect("scan");

        assert!(reply.files.is_empty());
        assert!(reply.skipped.is_empty());
        assert!(reply.unreadable.is_empty());
    }

    #[test]
    fn a_non_recursive_scan_skips_subfolders() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).expect("create subfolder");
        std::fs::write(sub.join("take.wav"), wav_bytes()).expect("write");

        let reply = scan_folder(dir.path(), false).expect("scan");

        assert!(reply.files.is_empty());
        assert_eq!(reply.skipped.len(), 1);
        assert_eq!(reply.skipped[0].reason, "depth_limit");
    }

    #[test]
    fn a_non_audio_file_is_skipped_with_its_reason() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("notes.txt"), b"text").expect("write");

        let reply = scan_folder(dir.path(), true).expect("scan");

        assert!(reply.files.is_empty());
        assert_eq!(reply.skipped[0].reason, "extension");
    }

    #[test]
    fn a_missing_folder_is_an_audio_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let err = scan_folder(dir.path().join("absent"), true).expect_err("missing folder");

        assert!(
            matches!(
                err,
                ShellError::Audio(slate_audio::AudioError::NotADirectory { .. })
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn every_skip_reason_has_a_stable_identifier() {
        use slate_audio::SkipReason;

        let cases = [
            (SkipReason::Hidden, "hidden"),
            (SkipReason::Symlink, "symlink"),
            (SkipReason::SymlinkLoop, "symlink_loop"),
            (SkipReason::DepthLimit, "depth_limit"),
            (SkipReason::Extension, "extension"),
            (SkipReason::MagicBytes, "magic_bytes"),
            (SkipReason::Unreadable, "unreadable"),
            (SkipReason::NotAFile, "not_a_file"),
        ];

        for (reason, expected) in cases {
            assert_eq!(skip_reason(reason), expected, "for {reason:?}");
        }
    }
}
