//! `export_write` over IPC: the CSV or JSONL the front end already rendered.
//!
//! The column set and the quoting live in `apps/desktop/src/lib/export.ts`, so this module
//! only writes the bytes the recordist confirmed in the save dialog. The write goes to a
//! sibling temporary file that is renamed over the target, so a failed write cannot leave a
//! half-written export behind.

use std::path::Path;

use crate::ShellError;

/// Write `contents` to `path`, replacing any file already there.
///
/// The save dialog has already asked about overwriting, so replacing is the expected
/// behaviour rather than an error.
///
/// # Errors
///
/// Returns [`ShellError::Invalid`] when the path is empty, and [`ShellError::Export`] when
/// the file cannot be written.
pub fn write_export(path: &str, contents: &str) -> Result<usize, ShellError> {
    if path.trim() == "" {
        return Err(ShellError::Invalid("the export has no path".to_string()));
    }
    let target = Path::new(path);
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = target.file_name().map_or_else(
        || "export".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let temporary = parent.join(format!(".{name}.slate-tmp"));

    std::fs::write(&temporary, contents).map_err(|source| ShellError::Export {
        path: temporary.display().to_string(),
        reason: source.to_string(),
    })?;
    std::fs::rename(&temporary, target).map_err(|source| {
        let _ = std::fs::remove_file(&temporary);
        ShellError::Export {
            path: target.display().to_string(),
            reason: source.to_string(),
        }
    })?;
    Ok(contents.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_csv_export_is_written_byte_for_byte() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("queue.csv");
        let contents = "file,cat_id\na.wav,DOORCreak\n";

        let bytes = write_export(&path.display().to_string(), contents).expect("write");

        assert_eq!(bytes, contents.len());
        assert_eq!(std::fs::read_to_string(&path).expect("read"), contents);
    }

    #[test]
    fn a_jsonl_export_replaces_an_existing_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("queue.jsonl");
        std::fs::write(&path, "stale\n").expect("seed");

        write_export(&path.display().to_string(), "{\"file\":\"a.wav\"}\n").expect("write");

        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "{\"file\":\"a.wav\"}\n"
        );
    }

    #[test]
    fn no_temporary_file_is_left_behind() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("queue.csv");

        write_export(&path.display().to_string(), "file\n").expect("write");

        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["queue.csv"]);
    }

    #[test]
    fn an_empty_path_is_refused() {
        let error = write_export("   ", "file\n").expect_err("no path");

        assert_eq!(error.kind(), "bad_request");
        assert!(matches!(error, ShellError::Invalid(_)), "got {error:?}");
    }

    #[test]
    fn a_missing_parent_reports_the_export_kind() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("absent").join("queue.csv");

        let error = write_export(&path.display().to_string(), "file\n").expect_err("no parent");

        assert_eq!(error.kind(), "export");
        assert!(matches!(error, ShellError::Export { .. }), "got {error:?}");
    }
}
