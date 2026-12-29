//! `rename_plan`, `rename_apply` and `rename_undo` over IPC.
//!
//! The tagger owns every decision: this module only turns the front end's strings into
//! [`slate_tagger::RenameRequest`]s, plans against the directory as it is now, and reports
//! what would move. A plan is rebuilt at apply time, so a file that appeared after the
//! preview blocks its row instead of being overwritten.

use std::path::Path;

use serde::{Deserialize, Serialize};
use slate_tagger::{
    apply, plan_renames, undo, Plan, PlanEntry, PlanOptions, RenameRequest, SkipReason,
};

use crate::ShellError;

/// One requested rename as the front end sends it.
#[derive(Debug, Clone, Deserialize)]
pub struct RenameRequestInput {
    /// The file as it is on disk.
    pub from: String,
    /// The desired file name, without a directory.
    pub to: String,
}

/// One planned rename as the front end receives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenamePlanEntry {
    /// The file as it is on disk.
    pub from: String,
    /// The name it would get.
    pub to: String,
    /// A stable skip identifier, absent when the row would be renamed.
    pub skip: Option<String>,
    /// A sentence a person can act on, absent when the row would be renamed.
    pub reason: Option<String>,
}

/// A plan over one directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenamePlanReply {
    /// The directory the plan applies to.
    pub directory: String,
    /// One entry per request, in request order.
    pub entries: Vec<RenamePlanEntry>,
    /// How many entries would be renamed.
    pub actionable: usize,
    /// How many entries are blocked.
    pub blocked: usize,
}

/// What an apply did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenameApplyReply {
    /// How many files were renamed.
    pub renamed: usize,
    /// How many entries were blocked and left alone.
    pub blocked: usize,
    /// Where the journal was written, empty when nothing was renamed.
    pub journal: String,
}

/// What an undo did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenameUndoReply {
    /// How many files were moved back.
    pub restored: usize,
    /// How many entries needed no action because the file was already back.
    pub already_restored: usize,
}

/// Plan a set of renames inside one directory.
///
/// # Errors
///
/// Returns [`ShellError::Invalid`] when the directory is empty.
pub fn rename_plan(
    directory: &str,
    requests: &[RenameRequestInput],
    allow_subfolders: bool,
) -> Result<RenamePlanReply, ShellError> {
    let plan = build_plan(directory, requests, allow_subfolders)?;
    Ok(RenamePlanReply {
        directory: plan.directory.display().to_string(),
        entries: plan.entries.iter().map(entry_reply).collect(),
        actionable: plan.actionable().count(),
        blocked: plan.blocked_count(),
    })
}

/// Apply the actionable rows of a plan, writing a journal before the first rename.
///
/// A blocked row is left alone rather than failing the run, so one collision cannot stop
/// the rest of the folder.
///
/// # Errors
///
/// Returns [`ShellError::Invalid`] when the directory is empty, and [`ShellError::Rename`]
/// when the journal cannot be written or a rename fails.
pub fn rename_apply(
    directory: &str,
    requests: &[RenameRequestInput],
    created: &str,
    allow_subfolders: bool,
) -> Result<RenameApplyReply, ShellError> {
    let plan = build_plan(directory, requests, allow_subfolders)?;
    let blocked = plan.blocked_count();
    let actionable = Plan {
        directory: plan.directory.clone(),
        entries: plan.actionable().cloned().collect(),
    };
    if actionable.entries.is_empty() {
        return Ok(RenameApplyReply {
            renamed: 0,
            blocked,
            journal: String::new(),
        });
    }
    let outcome = apply(&actionable, created)?;
    Ok(RenameApplyReply {
        renamed: outcome.renamed,
        blocked,
        journal: outcome.journal_path.display().to_string(),
    })
}

/// Undo a journal, restoring every name in reverse order.
///
/// # Errors
///
/// Returns [`ShellError::Invalid`] when the journal path is empty, and
/// [`ShellError::Rename`] when the journal cannot be read or a file already occupies the
/// name that would be restored.
pub fn rename_undo(journal: &str) -> Result<RenameUndoReply, ShellError> {
    if journal.trim() == "" {
        return Err(ShellError::Invalid("the undo has no journal".to_string()));
    }
    let outcome = undo(Path::new(journal))?;
    Ok(RenameUndoReply {
        restored: outcome.restored,
        already_restored: outcome.already_restored,
    })
}

/// Build the tagger's plan from the front end's requests.
fn build_plan(
    directory: &str,
    requests: &[RenameRequestInput],
    allow_subfolders: bool,
) -> Result<Plan, ShellError> {
    if directory.trim() == "" {
        return Err(ShellError::Invalid(
            "the rename plan has no directory".to_string(),
        ));
    }
    let requests: Vec<RenameRequest> = requests
        .iter()
        .map(|request| RenameRequest::new(request.from.as_str(), request.to.as_str()))
        .collect();
    let options = PlanOptions {
        allow_subfolders,
        ..PlanOptions::default()
    };
    Ok(plan_renames(Path::new(directory), &requests, &options))
}

/// One planned entry in the shape the front end validates.
fn entry_reply(entry: &PlanEntry) -> RenamePlanEntry {
    RenamePlanEntry {
        from: entry.from.display().to_string(),
        to: entry.to.display().to_string(),
        skip: entry.skip.as_ref().map(|reason| reason.kind().to_string()),
        reason: entry.skip.as_ref().map(SkipReason::describe),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(from: &Path, to: &str) -> RenameRequestInput {
        RenameRequestInput {
            from: from.display().to_string(),
            to: to.to_string(),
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
        let plan = rename_plan(
            &dir.path().display().to_string(),
            &[request(&dir.path().join("a.wav"), "x.wav")],
            false,
        )
        .expect("plan");

        assert_eq!(plan.actionable, 1);
        assert_eq!(plan.blocked, 0);
        assert_eq!(plan.entries[0].skip, None);
        assert_eq!(plan.entries[0].reason, None);
        assert!(plan.entries[0].to.ends_with("x.wav"));
    }

    #[test]
    fn an_existing_target_blocks_the_row() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = rename_plan(
            &dir.path().display().to_string(),
            &[request(&dir.path().join("a.wav"), "b.wav")],
            false,
        )
        .expect("plan");

        assert_eq!(plan.actionable, 0);
        assert_eq!(plan.blocked, 1);
        assert_eq!(
            plan.entries[0].skip.as_deref(),
            Some("collision_with_existing")
        );
        assert!(plan.entries[0]
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("already exists")));
    }

    #[test]
    fn an_unchanged_name_blocks_the_row() {
        let dir = dir_with(&["a.wav"]);
        let plan = rename_plan(
            &dir.path().display().to_string(),
            &[request(&dir.path().join("a.wav"), "a.wav")],
            false,
        )
        .expect("plan");

        assert_eq!(plan.entries[0].skip.as_deref(), Some("unchanged"));
    }

    #[test]
    fn an_empty_directory_is_refused() {
        let error = rename_plan("", &[], false).expect_err("no directory");

        assert_eq!(error.kind(), "bad_request");
        assert!(matches!(error, ShellError::Invalid(_)), "got {error:?}");
    }

    #[test]
    fn an_empty_plan_has_no_entries() {
        let dir = dir_with(&[]);
        let plan = rename_plan(&dir.path().display().to_string(), &[], false).expect("plan");

        assert!(plan.entries.is_empty());
        assert_eq!(plan.actionable, 0);
        assert_eq!(plan.blocked, 0);
    }

    #[test]
    fn apply_renames_the_actionable_rows_and_writes_a_journal() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let reply = rename_apply(
            &dir.path().display().to_string(),
            &[
                request(&dir.path().join("a.wav"), "x.wav"),
                request(&dir.path().join("b.wav"), "y.wav"),
            ],
            "2026-12-26T00:00:00Z",
            false,
        )
        .expect("apply");

        assert_eq!(reply.renamed, 2);
        assert_eq!(reply.blocked, 0);
        assert!(Path::new(&reply.journal).is_file());
        assert_eq!(names(dir.path()), vec!["x.wav", "y.wav"]);
    }

    #[test]
    fn apply_leaves_a_blocked_row_alone() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let reply = rename_apply(
            &dir.path().display().to_string(),
            &[
                request(&dir.path().join("a.wav"), "b.wav"),
                request(&dir.path().join("b.wav"), "c.wav"),
            ],
            "t",
            false,
        )
        .expect("apply");

        assert_eq!(reply.renamed, 1);
        assert_eq!(reply.blocked, 1);
        assert_eq!(names(dir.path()), vec!["a.wav", "c.wav"]);
    }

    #[test]
    fn apply_with_nothing_actionable_writes_no_journal() {
        let dir = dir_with(&["a.wav"]);
        let reply = rename_apply(
            &dir.path().display().to_string(),
            &[request(&dir.path().join("a.wav"), "a.wav")],
            "t",
            false,
        )
        .expect("apply");

        assert_eq!(reply.renamed, 0);
        assert_eq!(reply.blocked, 1);
        assert_eq!(reply.journal, "");
        assert_eq!(names(dir.path()), vec!["a.wav"]);
    }

    #[test]
    fn undo_restores_every_name() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let applied = rename_apply(
            &dir.path().display().to_string(),
            &[
                request(&dir.path().join("a.wav"), "x.wav"),
                request(&dir.path().join("b.wav"), "y.wav"),
            ],
            "t",
            false,
        )
        .expect("apply");

        let undone = rename_undo(&applied.journal).expect("undo");

        assert_eq!(undone.restored, 2);
        assert_eq!(undone.already_restored, 0);
        assert_eq!(names(dir.path()), vec!["a.wav", "b.wav"]);
    }

    #[test]
    fn undo_twice_restores_nothing_the_second_time() {
        let dir = dir_with(&["a.wav"]);
        let applied = rename_apply(
            &dir.path().display().to_string(),
            &[request(&dir.path().join("a.wav"), "x.wav")],
            "t",
            false,
        )
        .expect("apply");

        rename_undo(&applied.journal).expect("first undo");
        let second = rename_undo(&applied.journal).expect("second undo");

        assert_eq!(second.restored, 0);
        assert_eq!(second.already_restored, 1);
    }

    #[test]
    fn an_empty_journal_path_is_refused() {
        let error = rename_undo("  ").expect_err("no journal");

        assert_eq!(error.kind(), "bad_request");
    }

    #[test]
    fn a_missing_journal_reports_the_rename_kind() {
        let dir = dir_with(&[]);
        let error = rename_undo(&dir.path().join("absent.json").display().to_string())
            .expect_err("missing");

        assert_eq!(error.kind(), "rename");
        assert!(matches!(error, ShellError::Tagger(_)), "got {error:?}");
    }
}
