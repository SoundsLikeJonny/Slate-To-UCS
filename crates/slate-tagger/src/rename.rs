//! Applying a plan, and undoing what an apply did.

use std::path::{Path, PathBuf};

use crate::journal::Journal;
use crate::plan::{name_text, Plan};
use crate::TaggerError;

/// What an apply did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyOutcome {
    /// The journal that was written, with one entry per completed rename.
    pub journal: Journal,
    /// Where the journal is written when at least one file was renamed; it does not exist
    /// otherwise.
    pub journal_path: PathBuf,
    /// How many files were renamed.
    pub renamed: usize,
}

/// What an undo did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoOutcome {
    /// How many files were moved back.
    pub restored: usize,
    /// How many journal entries needed no action because the file was already back.
    pub already_restored: usize,
}

/// Apply a plan, writing the journal with the first rename so a crash is recoverable.
///
/// Each rename is a single `rename` call inside one directory, which is atomic on every
/// supported platform; there is no window where a file has neither name. The journal is
/// written with the first completed rename and rewritten after every later one, so a crash
/// can leave the newest rename unrecorded while every earlier rename is on disk. A refused
/// apply that renames nothing, and an empty plan, write no journal at all, so a folder that
/// was not changed holds no file that claims otherwise. T046 owns the write-ahead journal
/// that would close the window between a rename and its record.
///
/// # Errors
///
/// Returns [`TaggerError::NotActionable`] when the plan has blocked entries,
/// [`TaggerError::WouldOverwrite`] when a destination appeared after planning,
/// [`TaggerError::Journal`] when the journal cannot be serialised, and
/// [`TaggerError::Io`] when a rename or a journal write fails, or when a path has no file
/// name or a name that is not valid UTF-8.
pub fn apply(plan: &Plan, created: &str) -> Result<ApplyOutcome, TaggerError> {
    if !plan.is_actionable() {
        return Err(TaggerError::NotActionable(plan.blocked_count()));
    }

    let mut journal = Journal::new(absolute(&plan.directory), created);
    let journal_path = journal.path_in(&plan.directory);
    let mut renamed = 0;

    for entry in plan.actionable() {
        if entry.to.exists() {
            return Err(TaggerError::WouldOverwrite {
                path: entry.to.clone(),
            });
        }
        // The names are read before the rename, so a path the journal cannot record leaves
        // the file untouched instead of renamed with no way back.
        let from_name = file_name(&entry.from)?;
        let to_name = file_name(&entry.to)?;
        std::fs::rename(&entry.from, &entry.to).map_err(|e| TaggerError::io(&entry.from, e))?;
        journal.push(from_name, to_name);
        journal.write_to(&plan.directory)?;
        renamed += 1;
    }

    Ok(ApplyOutcome {
        journal,
        journal_path,
        renamed,
    })
}

/// Undo a journal, restoring every name in reverse order.
///
/// An entry whose renamed file is already gone is counted as already restored rather than
/// treated as an error, so running undo twice is safe.
///
/// # Errors
///
/// Returns [`TaggerError::UndoBlocked`] when a file already occupies the name that would
/// be restored, [`TaggerError::Journal`] when the journal cannot be read or is not a
/// supported version, and [`TaggerError::Io`] when a rename fails.
pub fn undo(journal_path: &Path) -> Result<UndoOutcome, TaggerError> {
    let journal = Journal::read_from(journal_path)?;
    let mut restored = 0;
    let mut already_restored = 0;

    for entry in journal.entries.iter().rev() {
        let from = journal.directory.join(&entry.from);
        let to = journal.directory.join(&entry.to);
        if !to.exists() {
            already_restored += 1;
            continue;
        }
        if from.exists() {
            return Err(TaggerError::UndoBlocked { path: from });
        }
        std::fs::rename(&to, &from).map_err(|e| TaggerError::io(&to, e))?;
        restored += 1;
    }

    Ok(UndoOutcome {
        restored,
        already_restored,
    })
}

/// The final component of a path, as a string, for the journal.
///
/// The reason text comes from [`name_text`], so the plan's skip and this error name the
/// same problem in the same words.
///
/// # Errors
///
/// Returns [`TaggerError::Io`] with [`std::io::ErrorKind::InvalidInput`] naming the path.
fn file_name(path: &Path) -> Result<String, TaggerError> {
    name_text(path).map(str::to_owned).map_err(|problem| {
        TaggerError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidInput, problem.reason()),
        )
    })
}

/// The absolute form of a directory, so an undo works from any working directory.
///
/// Falls back to the path as given when it cannot be canonicalised, which keeps the
/// journal writable on a filesystem that does not support it.
fn absolute(directory: &Path) -> PathBuf {
    std::fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{plan_renames, PlanEntry, PlanOptions, RenameRequest};
    use sha2::{Digest, Sha256};
    use slate_audio::{write_pcm16, AudioBuffer};
    use std::ffi::OsString;

    fn dir_with(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        for name in names {
            std::fs::write(dir.path().join(name), name.as_bytes()).expect("write");
        }
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        entries(dir)
            .into_iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect()
    }

    /// Every file name and its bytes, sorted by the name's bytes, so a comparison does not
    /// depend on the order the filesystem lists them in.
    fn entries(dir: &Path) -> Vec<(OsString, Vec<u8>)> {
        let mut out: Vec<(OsString, Vec<u8>)> = std::fs::read_dir(dir)
            .expect("read dir")
            .flatten()
            .filter(|e| {
                !e.file_name()
                    .to_string_lossy()
                    .starts_with(crate::JOURNAL_PREFIX)
            })
            .map(|e| {
                let bytes = std::fs::read(e.path()).expect("read");
                (e.file_name(), bytes)
            })
            .collect();
        out.sort_by(|a, b| a.0.as_encoded_bytes().cmp(b.0.as_encoded_bytes()));
        out
    }

    fn plan_for(dir: &Path, pairs: &[(&str, &str)]) -> Plan {
        let requests: Vec<RenameRequest> = pairs
            .iter()
            .map(|(from, to)| RenameRequest::new(dir.join(from), *to))
            .collect();
        plan_renames(dir, &requests, &PlanOptions::default())
    }

    #[test]
    fn apply_renames_every_actionable_entry() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav"), ("b.wav", "y.wav")]);

        let outcome = apply(&plan, "2026-11-14T09:00:00Z").expect("apply");

        assert_eq!(outcome.renamed, 2);
        assert_eq!(names(dir.path()), vec!["x.wav", "y.wav"]);
    }

    #[test]
    fn apply_writes_a_journal_beside_the_files() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);

        let outcome = apply(&plan, "2026-11-14T09:00:00Z").expect("apply");

        assert!(outcome.journal_path.exists());
        assert_eq!(
            outcome.journal_path.file_name().unwrap().to_string_lossy(),
            "slate-undo-2026-11-14T09-00-00Z.json"
        );
        assert_eq!(outcome.journal.entries.len(), 1);
        assert_eq!(outcome.journal.entries[0].from, "a.wav");
        assert_eq!(outcome.journal.entries[0].to, "x.wav");
    }

    #[test]
    fn apply_refuses_a_plan_with_a_blocked_entry() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "b.wav")]);

        let err = apply(&plan, "t").expect_err("blocked");

        assert_eq!(err.kind(), "not_actionable");
        assert_eq!(names(dir.path()), vec!["a.wav", "b.wav"]);
    }

    #[test]
    fn apply_refuses_a_destination_that_appeared_after_planning() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);
        std::fs::write(dir.path().join("x.wav"), b"late").expect("write");

        let err = apply(&plan, "t").expect_err("race");

        assert_eq!(err.kind(), "would_overwrite");
        assert!(dir.path().join("a.wav").exists());
        assert_eq!(
            std::fs::read(dir.path().join("x.wav")).expect("read"),
            b"late"
        );
    }

    #[test]
    fn an_empty_plan_applies_and_writes_no_journal() {
        let dir = dir_with(&[]);
        let plan = plan_for(dir.path(), &[]);

        let outcome = apply(&plan, "t").expect("apply");

        assert_eq!(outcome.renamed, 0);
        assert!(outcome.journal.entries.is_empty());
        assert!(!outcome.journal_path.exists());
    }

    #[test]
    fn a_refused_apply_leaves_no_journal() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);
        std::fs::write(dir.path().join("x.wav"), b"late").expect("write");

        apply(&plan, "2026-11-14T09:00:00Z").expect_err("race");

        let journals: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(crate::JOURNAL_PREFIX))
            .collect();
        assert!(journals.is_empty(), "journals: {journals:?}");
    }

    #[test]
    fn a_refusal_after_a_rename_leaves_a_journal_of_what_happened() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav"), ("b.wav", "y.wav")]);
        std::fs::write(dir.path().join("y.wav"), b"late").expect("write");

        let err = apply(&plan, "2026-11-14T09:00:00Z").expect_err("race");

        assert_eq!(err.kind(), "would_overwrite");
        assert_eq!(names(dir.path()), vec!["b.wav", "x.wav", "y.wav"]);
        let path = dir.path().join(Journal::file_name("2026-11-14T09:00:00Z"));
        let journal = Journal::read_from(&path).expect("journal");
        assert_eq!(journal.entries.len(), 1);
        assert_eq!(journal.entries[0].from, "a.wav");
        assert_eq!(journal.entries[0].to, "x.wav");
    }

    #[test]
    fn undo_restores_every_name() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let before = names(dir.path());
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav"), ("b.wav", "y.wav")]);
        let outcome = apply(&plan, "t").expect("apply");

        let undo = undo(&outcome.journal_path).expect("undo");

        assert_eq!(undo.restored, 2);
        assert_eq!(undo.already_restored, 0);
        assert_eq!(names(dir.path()), before);
    }

    #[test]
    fn undo_restores_the_bytes_of_each_file() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);
        let outcome = apply(&plan, "t").expect("apply");

        undo(&outcome.journal_path).expect("undo");

        assert_eq!(
            std::fs::read(dir.path().join("a.wav")).expect("read"),
            b"a.wav"
        );
    }

    #[test]
    fn apply_then_undo_restores_names_and_contents_byte_for_byte() {
        let dir = tempfile::tempdir().expect("temp dir");
        let contents: [(&str, &[u8]); 2] = [
            ("a.wav", b"\x00\x01\xfe\xffRIFF"),
            ("b.wav", b"not a wave at all\x00"),
        ];
        for (name, bytes) in contents {
            std::fs::write(dir.path().join(name), bytes).expect("write");
        }
        let before = entries(dir.path());
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav"), ("b.wav", "y.wav")]);

        let outcome = apply(&plan, "t").expect("apply");

        assert_eq!(outcome.renamed, 2);
        assert!(outcome.journal_path.exists());
        assert_eq!(names(dir.path()), vec!["x.wav", "y.wav"]);

        let undo = undo(&outcome.journal_path).expect("undo");

        assert_eq!(undo.restored, 2);
        assert_eq!(undo.already_restored, 0);
        assert_eq!(entries(dir.path()), before);
        for (name, bytes) in contents {
            assert_eq!(std::fs::read(dir.path().join(name)).expect("read"), bytes);
        }
    }

    #[test]
    fn undo_twice_is_safe() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);
        let outcome = apply(&plan, "t").expect("apply");
        undo(&outcome.journal_path).expect("first undo");

        let second = undo(&outcome.journal_path).expect("second undo");

        assert_eq!(second.restored, 0);
        assert_eq!(second.already_restored, 1);
        assert_eq!(names(dir.path()), vec!["a.wav"]);
    }

    #[test]
    fn undo_refuses_when_the_original_name_is_taken() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);
        let outcome = apply(&plan, "t").expect("apply");
        std::fs::write(dir.path().join("a.wav"), b"new").expect("write");

        let err = undo(&outcome.journal_path).expect_err("blocked");

        assert_eq!(err.kind(), "undo_blocked");
        assert_eq!(
            std::fs::read(dir.path().join("a.wav")).expect("read"),
            b"new"
        );
        assert!(dir.path().join("x.wav").exists());
    }

    #[test]
    fn a_swap_is_refused_because_the_target_still_exists() {
        let dir = dir_with(&["a.wav", "b.wav"]);

        let plan = plan_for(dir.path(), &[("a.wav", "b.wav"), ("b.wav", "a.wav")]);

        assert_eq!(
            plan.entries[0].skip,
            Some(crate::plan::SkipReason::CollisionWithExisting(
                dir.path().join("b.wav")
            ))
        );
        assert_eq!(plan.blocked_count(), 2);
    }

    #[test]
    fn undo_reverses_in_order() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "c.wav"), ("b.wav", "d.wav")]);
        let outcome = apply(&plan, "t").expect("apply");
        assert_eq!(names(dir.path()), vec!["c.wav", "d.wav"]);

        undo(&outcome.journal_path).expect("undo");

        assert_eq!(names(dir.path()), vec!["a.wav", "b.wav"]);
    }

    #[test]
    fn the_journal_records_an_absolute_directory() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);

        let outcome = apply(&plan, "t").expect("apply");

        assert!(outcome.journal.directory.is_absolute());
        assert_eq!(
            outcome.journal.directory,
            std::fs::canonicalize(dir.path()).expect("canonical")
        );
    }

    #[test]
    fn apply_refuses_a_source_path_with_no_file_name() {
        let dir = dir_with(&["a.wav"]);
        let plan = Plan {
            directory: dir.path().to_path_buf(),
            entries: vec![PlanEntry {
                from: PathBuf::from("/"),
                to: dir.path().join("x.wav"),
                skip: None,
            }],
        };

        let err = apply(&plan, "t").expect_err("no file name");

        assert_eq!(err.kind(), "io");
        assert!(
            err.to_string().contains("the path has no file name"),
            "got {err}"
        );
        assert_eq!(names(dir.path()), vec!["a.wav"]);
    }

    #[cfg(unix)]
    #[test]
    fn apply_refuses_a_destination_with_a_non_utf8_name() {
        use std::os::unix::ffi::OsStrExt;

        let dir = dir_with(&["a.wav"]);
        let plan = Plan {
            directory: dir.path().to_path_buf(),
            entries: vec![PlanEntry {
                from: dir.path().join("a.wav"),
                to: dir.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9.wav")),
                skip: None,
            }],
        };

        let err = apply(&plan, "t").expect_err("non utf-8");

        assert_eq!(err.kind(), "io");
        assert!(
            err.to_string().contains("the file name is not valid UTF-8"),
            "got {err}"
        );
        assert_eq!(names(dir.path()), vec!["a.wav"]);
    }

    // macOS refuses a non-UTF-8 file name with EILSEQ, so the input cannot exist there.
    #[cfg(target_os = "linux")]
    #[test]
    fn apply_refuses_a_plan_with_a_non_utf8_name() {
        use std::os::unix::ffi::OsStrExt;

        let dir = dir_with(&[]);
        let from = dir.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9.wav"));
        std::fs::write(&from, b"x").expect("write");
        let plan = plan_renames(
            dir.path(),
            &[RenameRequest::new(from.clone(), "b.wav")],
            &PlanOptions::default(),
        );

        let err = apply(&plan, "t").expect_err("blocked");

        assert_eq!(err.kind(), "not_actionable");
        assert!(from.exists());
        assert_eq!(entries(dir.path()).len(), 1);
    }

    #[test]
    fn apply_leaves_no_temporary_files() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav"), ("b.wav", "y.wav")]);

        apply(&plan, "t").expect("apply");

        let leftovers: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    #[test]
    fn a_rename_leaves_the_file_contents_untouched() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.wav");
        let buffer = AudioBuffer::new(8_000, 1, vec![0.25; 16]).expect("buffer");
        write_pcm16(&path, &buffer).expect("written");
        let before = Sha256::digest(std::fs::read(&path).expect("read"));
        let plan = plan_for(dir.path(), &[("a.wav", "x.wav")]);

        apply(&plan, "t").expect("apply");

        let after = Sha256::digest(std::fs::read(dir.path().join("x.wav")).expect("read"));
        assert_eq!(before, after);
        assert!(!path.exists());
    }
}
