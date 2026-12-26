//! Turning a scan plan into rename requests, and applying them.
//!
//! `slate scan` records one row per file with the UCS filename it predicted. This module
//! turns those rows into the requests [`slate_tagger::plan_renames`] validates, groups them
//! by directory so a nested plan renames inside each folder, and applies or copies the
//! actionable ones. Nothing here decides a name: the plan already carries it, and the
//! tagger already refuses an unsafe one.
//!
//! A row is skipped rather than failing the run when it recorded a scan failure, carries no
//! filename, sits outside the directory the command was given, or sits in a subdirectory
//! without `--recursive`. A row the tagger blocks, such as one whose target already exists,
//! is skipped too, so one collision cannot stop the other files in the folder.

use std::path::{Path, PathBuf};

use slate_tagger::{
    apply, plan_renames, Plan, PlanEntry, PlanOptions, RenameRequest, SkipReason, TaggerError,
};
use thiserror::Error;

use crate::scan::{ScanError, ScanState};

/// Why a row will not be renamed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameSkip {
    /// The scan recorded a failure for this file.
    Failed,
    /// The scan produced no filename for this file.
    NoFilename,
    /// The file is not inside the directory the command was given.
    OutsideDirectory,
    /// The file is in a subdirectory and `--recursive` was not given.
    NotRecursive,
    /// The tagger refused the rename.
    Blocked(SkipReason),
}

impl RenameSkip {
    /// A stable, lower-snake-case identifier for the CLI and the UI.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::NoFilename => "no_filename",
            Self::OutsideDirectory => "outside_directory",
            Self::NotRecursive => "not_recursive",
            Self::Blocked(reason) => reason.kind(),
        }
    }

    /// A sentence a person can act on.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Failed => "the scan failed for this file".to_string(),
            Self::NoFilename => "the scan produced no filename".to_string(),
            Self::OutsideDirectory => "the file is outside the directory".to_string(),
            Self::NotRecursive => "the file is in a subdirectory; pass --recursive".to_string(),
            Self::Blocked(reason) => reason.describe(),
        }
    }
}

/// One row of a rename plan: one file, the name it would get, and why it will not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameRow {
    /// The file as it is on disk.
    pub from: PathBuf,
    /// The path it would get, empty when the row was skipped before planning.
    pub to: PathBuf,
    /// Why the row will not be renamed, if it will not be.
    pub skip: Option<RenameSkip>,
}

impl RenameRow {
    /// Whether this row would be renamed.
    #[must_use]
    pub fn is_actionable(&self) -> bool {
        self.skip.is_none()
    }
}

/// A rename plan over every row of a scan plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePlan {
    /// The directory the command was given.
    pub directory: PathBuf,
    /// One row per scan row, in scan order.
    pub rows: Vec<RenameRow>,
}

impl RenamePlan {
    /// The rows that would be renamed.
    pub fn actionable(&self) -> impl Iterator<Item = &RenameRow> {
        self.rows.iter().filter(|row| row.is_actionable())
    }

    /// How many rows are skipped.
    #[must_use]
    pub fn blocked_count(&self) -> usize {
        self.rows.iter().filter(|row| !row.is_actionable()).count()
    }

    /// Whether every row would be renamed.
    ///
    /// An empty plan is actionable: applying it does nothing and succeeds.
    #[must_use]
    pub fn is_actionable(&self) -> bool {
        self.blocked_count() == 0
    }

    /// The actionable rows, grouped by the directory they live in.
    fn groups(&self) -> Vec<(PathBuf, Vec<&RenameRow>)> {
        let mut groups: Vec<(PathBuf, Vec<&RenameRow>)> = Vec::new();
        for row in self.actionable() {
            let parent = parent_of(&row.from, &self.directory);
            match groups
                .iter_mut()
                .find(|(directory, _)| *directory == parent)
            {
                Some((_, rows)) => rows.push(row),
                None => groups.push((parent, vec![row])),
            }
        }
        groups
    }
}

/// What an apply or a copy did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenameOutcome {
    /// How many files were renamed.
    pub renamed: usize,
    /// How many files were copied.
    pub copied: usize,
    /// How many rows were skipped.
    pub blocked: usize,
    /// The journals that were written, one per directory.
    pub journals: Vec<PathBuf>,
}

/// Everything that can stop a rename run.
#[derive(Debug, Error)]
pub enum RenameError {
    /// The scan plan could not be read, or is not a version this build understands.
    #[error("{0}")]
    State(#[from] ScanError),

    /// The tagger refused the plan, a rename or a journal write.
    #[error("{0}")]
    Tagger(#[from] TaggerError),

    /// A file could not be copied, or the destination is already taken.
    #[error("{path}: {reason}")]
    Copy {
        /// The path involved.
        path: PathBuf,
        /// What went wrong.
        reason: String,
    },

    /// The request is not valid.
    #[error("{0}")]
    User(String),
}

/// Build a rename plan from a scan plan.
///
/// Every scan row becomes one rename row, in scan order. A row in a subdirectory of
/// `directory` is planned only when `recursive` is set, and a row outside `directory` is
/// never planned.
#[must_use]
pub fn plan_from_state(directory: &Path, state: &ScanState, recursive: bool) -> RenamePlan {
    let mut rows: Vec<Option<RenameRow>> = vec![None; state.rows.len()];
    let mut groups: Vec<(PathBuf, Vec<usize>)> = Vec::new();

    for (index, row) in state.rows.iter().enumerate() {
        let from = PathBuf::from(&row.path);
        let skip = if row.is_failed() {
            Some(RenameSkip::Failed)
        } else if row.filename.is_empty() {
            Some(RenameSkip::NoFilename)
        } else {
            scope(directory, &from, recursive)
        };
        match skip {
            Some(skip) => {
                rows[index] = Some(RenameRow {
                    from,
                    to: PathBuf::new(),
                    skip: Some(skip),
                });
            }
            None => {
                let parent = parent_of(&from, directory);
                match groups.iter_mut().find(|(group, _)| *group == parent) {
                    Some((_, indices)) => indices.push(index),
                    None => groups.push((parent, vec![index])),
                }
            }
        }
    }

    for (parent, indices) in &groups {
        let requests: Vec<RenameRequest> = indices
            .iter()
            .map(|index| {
                let row = &state.rows[*index];
                RenameRequest::new(PathBuf::from(&row.path), row.filename.clone())
            })
            .collect();
        let plan = plan_renames(parent, &requests, &PlanOptions::default());
        for (index, entry) in indices.iter().zip(plan.entries) {
            rows[*index] = Some(RenameRow {
                from: entry.from,
                to: entry.to,
                skip: entry.skip.map(RenameSkip::Blocked),
            });
        }
    }

    RenamePlan {
        directory: directory.to_path_buf(),
        rows: rows.into_iter().flatten().collect(),
    }
}

/// Rename every actionable row, writing one journal per directory before the first rename.
///
/// # Errors
///
/// Returns [`RenameError::Tagger`] when a journal cannot be written or a rename fails, and
/// [`RenameError::Tagger`] with [`TaggerError::WouldOverwrite`] when a destination appeared
/// after planning.
pub fn apply_plan(plan: &RenamePlan, created: &str) -> Result<RenameOutcome, RenameError> {
    let mut outcome = RenameOutcome {
        blocked: plan.blocked_count(),
        ..RenameOutcome::default()
    };
    for (directory, rows) in plan.groups() {
        let entries: Vec<PlanEntry> = rows
            .iter()
            .map(|row| PlanEntry {
                from: row.from.clone(),
                to: row.to.clone(),
                skip: None,
            })
            .collect();
        let group = Plan { directory, entries };
        let applied = apply(&group, created)?;
        outcome.renamed += applied.renamed;
        outcome.journals.push(applied.journal_path);
    }
    Ok(outcome)
}

/// Copy every actionable row into `target`, leaving the originals in place.
///
/// No journal is written, because nothing on disk was moved and there is nothing to undo.
///
/// # Errors
///
/// Returns [`RenameError::User`] when `target` is not a directory, and [`RenameError::Copy`]
/// when a destination already exists or a file cannot be copied.
pub fn copy_plan(plan: &RenamePlan, target: &Path) -> Result<RenameOutcome, RenameError> {
    if !target.is_dir() {
        return Err(RenameError::User(format!(
            "{}: not a directory",
            target.display()
        )));
    }
    let mut outcome = RenameOutcome {
        blocked: plan.blocked_count(),
        ..RenameOutcome::default()
    };
    for row in plan.actionable() {
        let name = row.to.file_name().ok_or_else(|| RenameError::Copy {
            path: row.to.clone(),
            reason: "the planned name has no file name".to_string(),
        })?;
        let destination = target.join(name);
        if destination.exists() {
            return Err(RenameError::Copy {
                path: destination,
                reason: "already exists; refusing to overwrite".to_string(),
            });
        }
        std::fs::copy(&row.from, &destination).map_err(|error| RenameError::Copy {
            path: row.from.clone(),
            reason: error.to_string(),
        })?;
        outcome.copied += 1;
    }
    Ok(outcome)
}

/// Why a row is out of scope, if it is.
fn scope(directory: &Path, from: &Path, recursive: bool) -> Option<RenameSkip> {
    let parent = parent_of(from, directory);
    if parent == directory {
        return None;
    }
    if !parent.starts_with(directory) {
        return Some(RenameSkip::OutsideDirectory);
    }
    if recursive {
        None
    } else {
        Some(RenameSkip::NotRecursive)
    }
}

/// The directory a file lives in, falling back to `directory` for a bare file name.
fn parent_of(from: &Path, directory: &Path) -> PathBuf {
    match from.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => directory.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{ScanRow, STATE_VERSION};

    fn row(path: &str, filename: &str) -> ScanRow {
        ScanRow {
            path: path.to_string(),
            modified_ms: 1_700_000_000_000,
            size: 1_600,
            transcript: "door creak".to_string(),
            cat_id: "DOORCreak".to_string(),
            decision: "confident".to_string(),
            confidence: 0.71,
            filename: filename.to_string(),
            keywords: vec!["Door".to_string()],
            error: None,
        }
    }

    fn state(rows: Vec<ScanRow>) -> ScanState {
        ScanState {
            state_version: STATE_VERSION,
            rows,
        }
    }

    fn dir_with(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        for name in names {
            std::fs::write(dir.path().join(name), name.as_bytes()).expect("write");
        }
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .expect("read dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with(slate_tagger::JOURNAL_PREFIX))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_clean_row_is_actionable() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "DOORCreak_Door Creak_NONE_NONE.wav",
            )]),
            false,
        );

        assert!(plan.is_actionable());
        assert_eq!(plan.blocked_count(), 0);
        assert_eq!(
            plan.rows[0].to,
            dir.path().join("DOORCreak_Door Creak_NONE_NONE.wav")
        );
    }

    #[test]
    fn a_failed_row_is_skipped() {
        let dir = dir_with(&["a.wav"]);
        let failed = ScanRow {
            error: Some("bad audio".to_string()),
            ..row(&dir.path().join("a.wav").display().to_string(), "x.wav")
        };

        let plan = plan_from_state(dir.path(), &state(vec![failed]), false);

        assert_eq!(plan.rows[0].skip, Some(RenameSkip::Failed));
        assert!(!plan.is_actionable());
    }

    #[test]
    fn a_row_without_a_filename_is_skipped() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "",
            )]),
            false,
        );

        assert_eq!(plan.rows[0].skip, Some(RenameSkip::NoFilename));
    }

    #[test]
    fn a_row_in_a_subfolder_is_skipped_without_recursive() {
        let dir = dir_with(&[]);
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        std::fs::write(dir.path().join("sub").join("a.wav"), b"x").expect("write");
        let path = dir.path().join("sub").join("a.wav").display().to_string();

        let plan = plan_from_state(dir.path(), &state(vec![row(&path, "b.wav")]), false);

        assert_eq!(plan.rows[0].skip, Some(RenameSkip::NotRecursive));
    }

    #[test]
    fn a_row_in_a_subfolder_is_planned_with_recursive() {
        let dir = dir_with(&[]);
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        std::fs::write(dir.path().join("sub").join("a.wav"), b"x").expect("write");
        let path = dir.path().join("sub").join("a.wav").display().to_string();

        let plan = plan_from_state(dir.path(), &state(vec![row(&path, "b.wav")]), true);

        assert!(plan.is_actionable());
        assert_eq!(plan.rows[0].to, dir.path().join("sub").join("b.wav"));
    }

    #[test]
    fn a_row_outside_the_directory_is_skipped_even_with_recursive() {
        let dir = dir_with(&[]);
        let other = dir_with(&["a.wav"]);
        let path = other.path().join("a.wav").display().to_string();

        let plan = plan_from_state(dir.path(), &state(vec![row(&path, "b.wav")]), true);

        assert_eq!(plan.rows[0].skip, Some(RenameSkip::OutsideDirectory));
    }

    #[test]
    fn a_bare_file_name_is_treated_as_inside_the_directory() {
        let dir = dir_with(&["a.wav"]);

        let plan = plan_from_state(dir.path(), &state(vec![row("a.wav", "b.wav")]), false);

        assert!(plan.is_actionable());
        assert_eq!(plan.rows[0].from, dir.path().join("a.wav"));
    }

    #[test]
    fn an_existing_target_blocks_the_row() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let path = dir.path().join("a.wav").display().to_string();

        let plan = plan_from_state(dir.path(), &state(vec![row(&path, "b.wav")]), false);

        assert_eq!(
            plan.rows[0].skip,
            Some(RenameSkip::Blocked(SkipReason::CollisionWithExisting(
                dir.path().join("b.wav")
            )))
        );
    }

    #[test]
    fn an_unchanged_name_blocks_the_row() {
        let dir = dir_with(&["a.wav"]);
        let path = dir.path().join("a.wav").display().to_string();

        let plan = plan_from_state(dir.path(), &state(vec![row(&path, "a.wav")]), false);

        assert_eq!(
            plan.rows[0].skip,
            Some(RenameSkip::Blocked(SkipReason::Unchanged))
        );
    }

    #[test]
    fn an_empty_plan_is_actionable() {
        let dir = dir_with(&[]);

        let plan = plan_from_state(dir.path(), &state(Vec::new()), false);

        assert!(plan.is_actionable());
        assert_eq!(plan.rows.len(), 0);
        assert_eq!(plan.actionable().count(), 0);
    }

    #[test]
    fn rows_keep_scan_order_across_directories() {
        let dir = dir_with(&["a.wav"]);
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        std::fs::write(dir.path().join("sub").join("b.wav"), b"x").expect("write");
        let first = dir.path().join("a.wav").display().to_string();
        let second = dir.path().join("sub").join("b.wav").display().to_string();

        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(&first, "x.wav"), row(&second, "y.wav")]),
            true,
        );

        assert_eq!(plan.rows[0].from, dir.path().join("a.wav"));
        assert_eq!(plan.rows[1].from, dir.path().join("sub").join("b.wav"));
    }

    #[test]
    fn every_skip_kind_is_distinct_and_has_a_sentence() {
        let kinds = [
            RenameSkip::Failed,
            RenameSkip::NoFilename,
            RenameSkip::OutsideDirectory,
            RenameSkip::NotRecursive,
            RenameSkip::Blocked(SkipReason::Unchanged),
        ];
        let names: Vec<&str> = kinds.iter().map(RenameSkip::kind).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();

        assert_eq!(names.len(), unique.len(), "kinds: {names:?}");
        for skip in &kinds {
            assert!(!skip.describe().is_empty(), "{skip:?} has no sentence");
        }
    }

    #[test]
    fn a_blocked_skip_reports_the_tagger_kind() {
        let skip = RenameSkip::Blocked(SkipReason::TooLong(300));

        assert_eq!(skip.kind(), "too_long");
        assert!(skip.describe().contains("300"), "got {}", skip.describe());
    }

    #[test]
    fn apply_renames_every_actionable_row() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = plan_from_state(
            dir.path(),
            &state(vec![
                row(&dir.path().join("a.wav").display().to_string(), "x.wav"),
                row(&dir.path().join("b.wav").display().to_string(), "y.wav"),
            ]),
            false,
        );

        let outcome = apply_plan(&plan, "2026-12-26T00:00:00Z").expect("apply");

        assert_eq!(outcome.renamed, 2);
        assert_eq!(outcome.copied, 0);
        assert_eq!(outcome.blocked, 0);
        assert_eq!(outcome.journals.len(), 1);
        assert_eq!(names(dir.path()), vec!["x.wav", "y.wav"]);
    }

    #[test]
    fn apply_leaves_a_blocked_row_alone() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = plan_from_state(
            dir.path(),
            &state(vec![
                row(&dir.path().join("a.wav").display().to_string(), "b.wav"),
                row(&dir.path().join("b.wav").display().to_string(), "c.wav"),
            ]),
            false,
        );

        let outcome = apply_plan(&plan, "t").expect("apply");

        assert_eq!(outcome.renamed, 1);
        assert_eq!(outcome.blocked, 1);
        assert_eq!(names(dir.path()), vec!["a.wav", "c.wav"]);
    }

    #[test]
    fn apply_writes_one_journal_per_directory() {
        let dir = dir_with(&["a.wav"]);
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        std::fs::write(dir.path().join("sub").join("b.wav"), b"x").expect("write");
        let plan = plan_from_state(
            dir.path(),
            &state(vec![
                row(&dir.path().join("a.wav").display().to_string(), "x.wav"),
                row(
                    &dir.path().join("sub").join("b.wav").display().to_string(),
                    "y.wav",
                ),
            ]),
            true,
        );

        let outcome = apply_plan(&plan, "t").expect("apply");

        assert_eq!(outcome.renamed, 2);
        assert_eq!(outcome.journals.len(), 2);
        for journal in &outcome.journals {
            assert!(journal.is_file(), "{} is missing", journal.display());
        }
    }

    #[test]
    fn an_empty_plan_applies_nothing_and_writes_no_journal() {
        let dir = dir_with(&[]);
        let plan = plan_from_state(dir.path(), &state(Vec::new()), false);

        let outcome = apply_plan(&plan, "t").expect("apply");

        assert_eq!(outcome, RenameOutcome::default());
        assert_eq!(std::fs::read_dir(dir.path()).expect("read dir").count(), 0);
    }

    #[test]
    fn apply_refuses_a_destination_that_appeared_after_planning() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )]),
            false,
        );
        std::fs::write(dir.path().join("x.wav"), b"late").expect("write");

        let error = apply_plan(&plan, "t").expect_err("race");

        assert!(
            matches!(
                error,
                RenameError::Tagger(TaggerError::WouldOverwrite { .. })
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn copy_leaves_the_originals_and_writes_no_journal() {
        let dir = dir_with(&["a.wav"]);
        let out = tempfile::tempdir().expect("out");
        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )]),
            false,
        );

        let outcome = copy_plan(&plan, out.path()).expect("copy");

        assert_eq!(outcome.copied, 1);
        assert_eq!(outcome.renamed, 0);
        assert!(outcome.journals.is_empty());
        assert_eq!(names(dir.path()), vec!["a.wav"]);
        assert_eq!(names(out.path()), vec!["x.wav"]);
        assert_eq!(
            std::fs::read(out.path().join("x.wav")).expect("read"),
            b"a.wav"
        );
    }

    #[test]
    fn copy_refuses_an_existing_destination() {
        let dir = dir_with(&["a.wav"]);
        let out = dir_with(&["x.wav"]);
        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )]),
            false,
        );

        let error = copy_plan(&plan, out.path()).expect_err("taken");

        assert!(matches!(error, RenameError::Copy { .. }), "got {error:?}");
        assert_eq!(
            std::fs::read(out.path().join("x.wav")).expect("read"),
            b"x.wav"
        );
    }

    #[test]
    fn copy_into_a_missing_directory_is_a_user_error() {
        let dir = dir_with(&["a.wav"]);
        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )]),
            false,
        );

        let error = copy_plan(&plan, &dir.path().join("absent")).expect_err("missing");

        assert!(matches!(error, RenameError::User(_)), "got {error:?}");
    }

    #[test]
    fn copy_skips_a_blocked_row() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let out = tempfile::tempdir().expect("out");
        let plan = plan_from_state(
            dir.path(),
            &state(vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "b.wav",
            )]),
            false,
        );

        let outcome = copy_plan(&plan, out.path()).expect("copy");

        assert_eq!(outcome.copied, 0);
        assert_eq!(outcome.blocked, 1);
        assert_eq!(std::fs::read_dir(out.path()).expect("read dir").count(), 0);
    }

    #[test]
    fn a_state_error_is_reported_through_the_rename_error() {
        let error = RenameError::from(ScanError::User("bad".to_string()));

        assert_eq!(error.to_string(), "bad");
    }

    #[test]
    fn a_tagger_error_is_reported_through_the_rename_error() {
        let error = RenameError::from(TaggerError::NotActionable(2));

        assert!(error.to_string().contains('2'), "got {error}");
    }

    #[test]
    fn a_copy_error_names_the_path_and_the_reason() {
        let error = RenameError::Copy {
            path: PathBuf::from("/slates/x.wav"),
            reason: "already exists".to_string(),
        };

        assert_eq!(error.to_string(), "/slates/x.wav: already exists");
    }

    #[test]
    fn a_user_error_is_reported_verbatim() {
        let error = RenameError::User("--plan is required".to_string());

        assert_eq!(error.to_string(), "--plan is required");
    }
}
