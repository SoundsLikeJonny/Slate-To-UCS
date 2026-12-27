//! The folder and file pickers, reduced to the string the front end receives.
//!
//! The dialog belongs to the Tauri crate, which owns the window. What is left to test is the
//! boundary: a cancelled picker is not an error, and a path that is not valid UTF-8 still
//! crosses IPC as text.

use std::path::PathBuf;

/// The path a picker returned, or `None` when the recordist cancelled it.
///
/// A cancelled picker is a normal outcome rather than an error, so the UI keeps the folder it
/// already had and shows no message.
#[must_use]
pub fn picked_path(selected: Option<PathBuf>) -> Option<String> {
    selected.map(|path| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_picker_is_none() {
        assert_eq!(picked_path(None), None);
    }

    #[test]
    fn a_picked_folder_becomes_its_text() {
        let picked = picked_path(Some(PathBuf::from("/slates/roll_01")));

        assert_eq!(picked.as_deref(), Some("/slates/roll_01"));
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_becomes_its_lossy_text() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let picked = picked_path(Some(PathBuf::from(OsStr::from_bytes(b"/slates_\xff"))));

        assert_eq!(picked.as_deref(), Some("/slates_\u{fffd}"));
    }
}
