//! Folder scanning for the review queue.
//!
//! Every path in a reply crosses the IPC boundary as a string. A path that is not valid
//! UTF-8 serialises as its lossy text rather than failing the reply, because one such
//! filename must not lose the other files in the folder.

use std::path::{Path, PathBuf};

use serde::{Serialize, Serializer};
use slate_audio::{scan, ScanOptions};

use crate::ShellError;

/// Serialise a path as a string, replacing any byte that is not valid UTF-8.
///
/// `PathBuf`'s own `Serialize` returns an error for such a path, which would fail the whole
/// reply for one file. [`ScannedFile::name`] already carries the lossy text, so the two
/// fields agree.
pub(crate) fn serialize_path<S>(path: &Path, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_str(&path.to_string_lossy())
}

/// One audio file the walk found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScannedFile {
    /// The file's path, serialised as its lossy text.
    ///
    /// `to_string_lossy` replaces each byte that is not valid UTF-8 with U+FFFD, so this
    /// string does not resolve on disk and two different non-UTF-8 names can collapse to
    /// one string. T022 sends the path back over IPC for the rename plan, apply and undo,
    /// so the original bytes must cross the boundary by then.
    #[serde(serialize_with = "serialize_path")]
    pub path: PathBuf,
    /// The file name, which the queue row shows.
    pub name: String,
}

/// A path the walk skipped, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkippedPath {
    /// The path that was skipped, serialised as its lossy text.
    #[serde(serialize_with = "serialize_path")]
    pub path: PathBuf,
    /// The skip reason as a stable identifier.
    ///
    /// `&'static str` serialises but cannot deserialise, so this type is a reply only and
    /// derives no `Deserialize`. A round trip needs `String`.
    pub reason: &'static str,
}

/// A directory the walk could not list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnreadablePath {
    /// The directory, serialised as its lossy text.
    #[serde(serialize_with = "serialize_path")]
    pub path: PathBuf,
    /// The operating system's message, kept verbatim.
    pub message: String,
}

/// What a folder scan found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanReply {
    /// The folder that was walked, serialised as its lossy text.
    #[serde(serialize_with = "serialize_path")]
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
                reason: entry.reason.kind(),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The sixteen bytes `has_audio_magic` reads, so a fixture needs no real audio payload.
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
    fn a_nested_file_is_found_when_recursive() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("rolls/roll_01");
        std::fs::create_dir_all(&nested).expect("create nested");
        std::fs::write(nested.join("take.wav"), wav_bytes()).expect("write");

        let reply = scan_folder(dir.path(), true).expect("scan");

        assert_eq!(reply.files.len(), 1);
        assert_eq!(reply.files[0].path, nested.join("take.wav"));
        assert!(reply.skipped.is_empty());
    }

    #[test]
    fn files_come_back_sorted_through_the_adapter() {
        let dir = tempfile::tempdir().expect("temp dir");
        for name in ["c.wav", "a.wav", "b.wav"] {
            std::fs::write(dir.path().join(name), wav_bytes()).expect("write");
        }

        let reply = scan_folder(dir.path(), true).expect("scan");

        let names: Vec<&str> = reply.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["a.wav", "b.wav", "c.wav"]);
    }

    #[test]
    fn a_reply_serialises_every_field() {
        let reply = ScanReply {
            root: PathBuf::from("/slates"),
            files: vec![ScannedFile {
                path: PathBuf::from("/slates/take.wav"),
                name: "take.wav".to_string(),
            }],
            skipped: vec![SkippedPath {
                path: PathBuf::from("/slates/notes.txt"),
                reason: "extension",
            }],
            unreadable: vec![UnreadablePath {
                path: PathBuf::from("/slates/locked"),
                message: "permission denied".to_string(),
            }],
        };

        let json = serde_json::to_value(&reply).expect("serialise");

        assert_eq!(json["root"], "/slates");
        assert_eq!(json["files"][0]["path"], "/slates/take.wav");
        assert_eq!(json["files"][0]["name"], "take.wav");
        assert_eq!(json["skipped"][0]["path"], "/slates/notes.txt");
        assert_eq!(json["skipped"][0]["reason"], "extension");
        assert_eq!(json["unreadable"][0]["path"], "/slates/locked");
        assert_eq!(json["unreadable"][0]["message"], "permission denied");
    }

    #[test]
    fn an_empty_path_and_a_trailing_separator_serialise_as_their_text() {
        let empty =
            serialize_path(Path::new(""), serde_json::value::Serializer).expect("empty path");
        let trailing = serialize_path(Path::new("/slates/"), serde_json::value::Serializer)
            .expect("trailing separator");

        assert_eq!(empty, "");
        assert_eq!(trailing, "/slates/");
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_name_serialises_as_its_lossy_text() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let name = OsStr::from_bytes(b"take_\xff.wav");
        std::fs::write(dir.path().join(name), wav_bytes()).expect("write");

        let reply = scan_folder(dir.path(), true).expect("scan");
        assert_eq!(reply.files.len(), 1);
        let json = serde_json::to_value(&reply).expect("serialise");
        let path = json["files"][0]["path"].as_str().expect("path string");
        let name = json["files"][0]["name"].as_str().expect("name string");

        assert!(
            path.ends_with(name),
            "path {path} must end with name {name}"
        );
        assert!(name.contains('\u{fffd}'), "got {name}");
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_serialises_in_every_field() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let root = PathBuf::from(OsStr::from_bytes(b"/slates_\xff"));
        let skipped = PathBuf::from(OsStr::from_bytes(b"/slates_\xff/notes.txt"));
        let unreadable = PathBuf::from(OsStr::from_bytes(b"/slates_\xff/locked"));
        let reply = ScanReply {
            root: root.clone(),
            files: Vec::new(),
            skipped: vec![SkippedPath {
                path: skipped.clone(),
                reason: "extension",
            }],
            unreadable: vec![UnreadablePath {
                path: unreadable.clone(),
                message: "permission denied".to_string(),
            }],
        };

        assert!(
            serde_json::to_value(&root).is_err(),
            "PathBuf's own Serialize must fail for a non-UTF-8 path"
        );

        let json = serde_json::to_value(&reply).expect("serialise");

        assert_eq!(json["root"], root.to_string_lossy().as_ref());
        assert_eq!(
            json["skipped"][0]["path"],
            skipped.to_string_lossy().as_ref()
        );
        assert_eq!(
            json["unreadable"][0]["path"],
            unreadable.to_string_lossy().as_ref()
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_directory_reaches_the_unreadable_list() {
        use std::os::unix::fs::PermissionsExt;

        struct Restore(PathBuf);

        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            }
        }

        let dir = tempfile::tempdir().expect("temp dir");
        let locked = dir.path().join("locked");
        std::fs::create_dir(&locked).expect("create locked");
        std::fs::write(dir.path().join("take.wav"), wav_bytes()).expect("write");
        let _restore = Restore(locked.clone());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");

        let reply = scan_folder(dir.path(), true).expect("scan");

        assert_eq!(reply.files.len(), 1);
        assert_eq!(reply.unreadable.len(), 1);
        assert_eq!(reply.unreadable[0].path, locked);
        assert!(
            !reply.unreadable[0].message.is_empty(),
            "the reply must carry the operating system's message"
        );
    }
}
