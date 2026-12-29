//! Writing a file through a temporary sibling, so a crash cannot leave it half written.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::plan::NameProblem;
use crate::TaggerError;

/// Write `bytes` to a temporary file beside `path`, flush it, then rename it over `path`.
///
/// The temporary file is removed on any failure, so a refused rewrite leaves no residue
/// next to the take. Every failure names `path`, never the temporary file: the recordist
/// chose the first name and the second is gone after cleanup.
///
/// # Errors
///
/// Returns [`TaggerError::Io`] naming `path` when the temporary file cannot be created,
/// written or synced, when the rename fails, or when `path` has no file name.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), TaggerError> {
    let temp = temp_path(path)?;
    let written = (|| {
        let mut file = std::fs::File::create(&temp).map_err(|e| TaggerError::io(path, e))?;
        file.write_all(bytes)
            .map_err(|e| TaggerError::io(path, e))?;
        file.sync_all().map_err(|e| TaggerError::io(path, e))?;
        drop(file);
        std::fs::rename(&temp, path).map_err(|e| TaggerError::io(path, e))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// The temporary path a rewrite writes through, hidden and beside the original so the
/// rename stays inside one directory and therefore atomic.
///
/// Only one writer may target a given path at a time. Two writers to the same target get
/// the same temporary path, so one renames the other's bytes into place.
///
/// # Errors
///
/// Returns [`TaggerError::Io`] with [`std::io::ErrorKind::InvalidInput`] when `path` has no
/// file name, which is the refusal [`crate::plan`] makes for a source path.
pub(crate) fn temp_path(path: &Path) -> Result<PathBuf, TaggerError> {
    let name = path.file_name().ok_or_else(|| {
        TaggerError::io(
            path,
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                NameProblem::NoFileName.reason(),
            ),
        )
    })?;
    Ok(path.with_file_name(format!(".{}.slate-tmp", name.to_string_lossy())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_replaces_the_file_and_leaves_no_temporary() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.json");
        std::fs::write(&path, b"old").expect("write");

        write_atomic(&path, b"new").expect("atomic write");

        assert_eq!(std::fs::read(&path).expect("read"), b"new");
        assert!(!temp_path(&path).expect("temp path").exists());
    }

    #[test]
    fn a_failed_write_keeps_the_previous_bytes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.json");
        std::fs::write(&path, b"old").expect("write");
        std::fs::create_dir(temp_path(&path).expect("temp path")).expect("block the temp path");

        let err = write_atomic(&path, b"new").expect_err("blocked");

        assert_eq!(err.kind(), "io");
        assert_eq!(std::fs::read(&path).expect("read"), b"old");
    }

    #[test]
    fn a_failed_rename_removes_the_temporary_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.json");
        std::fs::create_dir(&path).expect("a directory at the target");

        let err = write_atomic(&path, b"new").expect_err("rename onto a directory");

        assert_eq!(err.kind(), "io");
        assert!(!temp_path(&path).expect("temp path").exists());
    }

    #[test]
    fn a_create_failure_names_the_target_not_the_temporary() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.json");
        std::fs::write(&path, b"old").expect("write");
        std::fs::create_dir(temp_path(&path).expect("temp path")).expect("block the temp path");

        let err = write_atomic(&path, b"new").expect_err("blocked");

        assert!(
            err.to_string().starts_with(&path.display().to_string()),
            "got {err}"
        );
        assert!(!err.to_string().contains("slate-tmp"), "got {err}");
    }

    #[test]
    fn the_temporary_path_is_hidden_beside_the_original() {
        assert_eq!(
            temp_path(Path::new("/slates/a.json")).expect("temp path"),
            PathBuf::from("/slates/.a.json.slate-tmp")
        );
    }

    #[test]
    fn a_temporary_path_for_a_path_without_a_file_name_is_refused() {
        let err = temp_path(Path::new("/")).expect_err("no file name");

        assert_eq!(err.kind(), "io");
        assert!(
            err.to_string().contains("the path has no file name"),
            "got {err}"
        );
    }

    #[test]
    fn a_write_to_a_path_without_a_file_name_is_refused() {
        let err = write_atomic(Path::new("/"), b"x").expect_err("no file name");

        assert_eq!(err.kind(), "io");
        assert_eq!(err.to_string(), "/: the path has no file name");
    }
}
