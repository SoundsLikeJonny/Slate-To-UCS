//! Writing a file through a temporary sibling, so a crash cannot leave it half written.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::TaggerError;

/// Write `bytes` to a temporary file beside `path`, flush it, then rename it over `path`.
///
/// The temporary file is removed on any failure, so a refused rewrite leaves no residue
/// next to the take.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), TaggerError> {
    let temp = temp_path(path);
    let written = (|| {
        let mut file = std::fs::File::create(&temp).map_err(|e| TaggerError::io(&temp, e))?;
        file.write_all(bytes)
            .map_err(|e| TaggerError::io(&temp, e))?;
        file.sync_all().map_err(|e| TaggerError::io(&temp, e))?;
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
pub(crate) fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(|| "slate".to_string(), |n| n.to_string_lossy().into_owned());
    path.with_file_name(format!(".{name}.slate-tmp"))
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
        assert!(!temp_path(&path).exists());
    }

    #[test]
    fn a_failed_write_keeps_the_previous_bytes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.json");
        std::fs::write(&path, b"old").expect("write");
        std::fs::create_dir(temp_path(&path)).expect("block the temp path");

        let err = write_atomic(&path, b"new").expect_err("blocked");

        assert_eq!(err.kind(), "io");
        assert_eq!(std::fs::read(&path).expect("read"), b"old");
    }

    #[test]
    fn the_temporary_path_is_hidden_beside_the_original() {
        assert_eq!(
            temp_path(Path::new("/slates/a.json")),
            PathBuf::from("/slates/.a.json.slate-tmp")
        );
    }

    #[test]
    fn a_temporary_path_for_a_path_without_a_file_name_is_still_beside_it() {
        assert_eq!(
            temp_path(Path::new("/")),
            PathBuf::from("/.slate.slate-tmp")
        );
    }
}
