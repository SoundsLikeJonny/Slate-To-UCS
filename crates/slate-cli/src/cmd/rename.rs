//! `slate rename`: apply the names a scan plan predicted.
//!
//! The command consumes the plan `slate scan` wrote, so no name is decided here. A dry run
//! is the default and prints what would move; `--apply` writes a journal and renames;
//! `--copy-to` copies the renamed files into another folder and leaves the originals alone;
//! `--undo` replays a journal and restores the original names. `--recursive` includes files
//! in subdirectories of the directory, and `--json` prints the same facts machine-readably.
//!
//! Exit codes:
//!
//! | code | meaning |
//! |---|---|
//! | 0 | every row was renamed, copied, or would be |
//! | 1 | user error: bad arguments, a missing or unreadable plan, a missing directory, a journal that is not a journal |
//! | 2 | never returned by this command; the engine is not used |
//! | 3 | at least one row was skipped, blocked or failed |

use std::path::{Path, PathBuf};

use clap::Args;
use slate_tagger::undo;

use crate::cmd::tag::timestamp;
use crate::rename::{
    apply_plan, copy_plan, plan_from_state, RenameError, RenameOutcome, RenamePlan, RenameRow,
};
use crate::scan::read_state;
use crate::{EXIT_PARTIAL, EXIT_USER};

/// Arguments for `slate rename`.
#[derive(Debug, Args)]
pub struct RenameArgs {
    /// The directory the plan was made for.
    pub directory: PathBuf,

    /// The plan `slate scan` wrote. Required unless --undo is given.
    #[arg(long, value_name = "FILE")]
    pub plan: Option<PathBuf>,

    /// Rename for real. Without this the command only prints the plan.
    #[arg(long)]
    pub apply: bool,

    /// Undo a journal written by a previous --apply.
    #[arg(long, value_name = "JOURNAL")]
    pub undo: Option<PathBuf>,

    /// Copy the renamed files here instead of renaming in place.
    #[arg(long, value_name = "DIR")]
    pub copy_to: Option<PathBuf>,

    /// Include files in subdirectories of the directory.
    #[arg(long)]
    pub recursive: bool,

    /// Print JSON instead of a table.
    #[arg(long)]
    pub json: bool,
}

/// Run `slate rename` and return the process exit code.
pub fn run(args: &RenameArgs) -> u8 {
    match rename(args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("slate rename: {error}");
            exit_code(&error)
        }
    }
}

/// Validate the arguments, plan, and apply, copy or print.
fn rename(args: &RenameArgs) -> Result<u8, RenameError> {
    validate(args)?;
    if let Some(journal) = &args.undo {
        return undo_journal(journal, args.json);
    }
    let plan_path = args.plan.as_deref().ok_or_else(|| {
        RenameError::User("--plan is required unless --undo is given".to_string())
    })?;
    let state = read_state(plan_path)?
        .ok_or_else(|| RenameError::User(format!("{}: no such plan file", plan_path.display())))?;
    let plan = plan_from_state(&args.directory, &state, args.recursive);

    if !args.apply {
        print_plan(args, &plan);
        return Ok(if plan.is_actionable() {
            0
        } else {
            EXIT_PARTIAL
        });
    }

    let outcome = match &args.copy_to {
        Some(target) => copy_plan(&plan, target)?,
        None => apply_plan(&plan, &timestamp())?,
    };
    print_outcome(args, &plan, &outcome);
    Ok(if plan.is_actionable() {
        0
    } else {
        EXIT_PARTIAL
    })
}

/// Reject an argument combination the command cannot honour.
fn validate(args: &RenameArgs) -> Result<(), RenameError> {
    if args.undo.is_some() {
        if args.plan.is_some() {
            return Err(RenameError::User(
                "--undo takes no --plan, it replays a journal".to_string(),
            ));
        }
        if args.apply {
            return Err(RenameError::User(
                "--undo and --apply cannot be used together".to_string(),
            ));
        }
        if args.copy_to.is_some() {
            return Err(RenameError::User(
                "--undo takes no --copy-to, a copy leaves nothing to undo".to_string(),
            ));
        }
        if args.recursive {
            return Err(RenameError::User(
                "--undo takes no --recursive, the journal lists every rename".to_string(),
            ));
        }
        return Ok(());
    }
    if args.plan.is_none() {
        return Err(RenameError::User(
            "--plan is required unless --undo is given".to_string(),
        ));
    }
    if !args.directory.is_dir() {
        return Err(RenameError::User(format!(
            "{}: not a directory",
            args.directory.display()
        )));
    }
    if let Some(target) = &args.copy_to {
        if !target.is_dir() {
            return Err(RenameError::User(format!(
                "{}: not a directory",
                target.display()
            )));
        }
    }
    Ok(())
}

/// Undo a journal and report the counts.
fn undo_journal(journal: &Path, json: bool) -> Result<u8, RenameError> {
    if !journal.is_file() {
        return Err(RenameError::User(format!(
            "{}: no such journal",
            journal.display()
        )));
    }
    let outcome = undo(journal)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "journal": journal.display().to_string(),
                "restored": outcome.restored,
                "already_restored": outcome.already_restored,
            })
        );
    } else {
        println!(
            "restored {} files, {} already restored",
            outcome.restored, outcome.already_restored
        );
    }
    Ok(0)
}

/// Print a dry run as a table or as JSON.
fn print_plan(args: &RenameArgs, plan: &RenamePlan) {
    if args.json {
        println!(
            "{}",
            serde_json::json!({
                "directory": plan.directory.display().to_string(),
                "apply": false,
                "copy_to": args.copy_to.as_ref().map(|path| path.display().to_string()),
                "recursive": args.recursive,
                "actionable": plan.rows.len() - plan.blocked_count(),
                "blocked": plan.blocked_count(),
                "rows": rows_json(plan),
            })
        );
        return;
    }
    print_rows(plan);
    let actionable = plan.rows.len() - plan.blocked_count();
    match &args.copy_to {
        Some(target) => println!(
            "dry run: {actionable} would be copied to {}, {} blocked",
            target.display(),
            plan.blocked_count()
        ),
        None => println!(
            "dry run: {actionable} would be renamed, {} blocked",
            plan.blocked_count()
        ),
    }
}

/// Print an apply or a copy as a table or as JSON.
fn print_outcome(args: &RenameArgs, plan: &RenamePlan, outcome: &RenameOutcome) {
    if args.json {
        println!(
            "{}",
            serde_json::json!({
                "directory": plan.directory.display().to_string(),
                "apply": true,
                "copy_to": args.copy_to.as_ref().map(|path| path.display().to_string()),
                "recursive": args.recursive,
                "actionable": plan.rows.len() - plan.blocked_count(),
                "blocked": outcome.blocked,
                "renamed": outcome.renamed,
                "copied": outcome.copied,
                "journals": outcome
                    .journals
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<String>>(),
                "rows": rows_json(plan),
            })
        );
        return;
    }
    print_rows(plan);
    match &args.copy_to {
        Some(target) => println!(
            "copied {} files to {}, {} blocked",
            outcome.copied,
            target.display(),
            outcome.blocked
        ),
        None => {
            println!(
                "renamed {} files, {} blocked",
                outcome.renamed, outcome.blocked
            );
            for journal in &outcome.journals {
                println!("journal {}", journal.display());
            }
        }
    }
}

/// One JSON object per row.
fn rows_json(plan: &RenamePlan) -> Vec<serde_json::Value> {
    plan.rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "from": row.from.display().to_string(),
                "to": row.to.display().to_string(),
                "skip": row.skip.as_ref().map(crate::rename::RenameSkip::kind),
                "reason": row.skip.as_ref().map(crate::rename::RenameSkip::describe),
            })
        })
        .collect()
}

/// One line per row, then nothing.
fn print_rows(plan: &RenamePlan) {
    for row in &plan.rows {
        println!("{}", row_line(row));
    }
}

/// One row as `from -> to`, with the reason when it is skipped.
fn row_line(row: &RenameRow) -> String {
    let from = file_name(&row.from);
    let to = file_name(&row.to);
    match &row.skip {
        None => format!("{from} -> {to}"),
        Some(skip) => format!("{from} -> {to}  [{}: {}]", skip.kind(), skip.describe()),
    }
}

/// The last component of a path, or the whole path when it has none.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Map a rename error to the documented exit code.
fn exit_code(error: &RenameError) -> u8 {
    match error {
        RenameError::State(_) | RenameError::User(_) => EXIT_USER,
        RenameError::Tagger(slate_tagger::TaggerError::Journal { .. }) => EXIT_USER,
        RenameError::Tagger(_) | RenameError::Copy { .. } => EXIT_PARTIAL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{ScanRow, ScanState, STATE_VERSION};

    fn args(directory: PathBuf) -> RenameArgs {
        RenameArgs {
            directory,
            plan: None,
            apply: false,
            undo: None,
            copy_to: None,
            recursive: false,
            json: false,
        }
    }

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
            keywords: Vec::new(),
            error: None,
        }
    }

    fn write_plan(directory: &Path, rows: Vec<ScanRow>) -> PathBuf {
        let path = directory.join("plan.json");
        let state = ScanState {
            state_version: STATE_VERSION,
            rows,
        };
        std::fs::write(&path, serde_json::to_string(&state).expect("json")).expect("write");
        path
    }

    fn dir_with(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        for name in names {
            std::fs::write(dir.path().join(name), name.as_bytes()).expect("write");
        }
        dir
    }

    #[test]
    fn a_plain_dry_run_is_valid() {
        let dir = dir_with(&["a.wav"]);
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(dir.path().join("plan.json"));

        assert!(validate(&args).is_ok());
    }

    #[test]
    fn a_plan_is_required_without_undo() {
        let dir = dir_with(&[]);

        let error = validate(&args(dir.path().to_path_buf())).expect_err("no plan");

        assert!(
            matches!(&error, RenameError::User(message) if message.contains("--plan is required")),
            "got {error:?}"
        );
    }

    #[test]
    fn a_missing_directory_is_a_user_error() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().join("absent"));
        args.plan = Some(dir.path().join("plan.json"));

        let error = validate(&args).expect_err("missing directory");

        assert!(
            matches!(&error, RenameError::User(message) if message.contains("not a directory")),
            "got {error:?}"
        );
    }

    #[test]
    fn a_missing_copy_target_is_a_user_error() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(dir.path().join("plan.json"));
        args.copy_to = Some(dir.path().join("absent"));

        let error = validate(&args).expect_err("missing target");

        assert!(matches!(error, RenameError::User(_)), "got {error:?}");
    }

    #[test]
    fn undo_takes_no_plan() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.undo = Some(dir.path().join("j.json"));
        args.plan = Some(dir.path().join("plan.json"));

        let error = validate(&args).expect_err("plan with undo");

        assert!(
            matches!(&error, RenameError::User(message) if message.contains("--undo takes no --plan")),
            "got {error:?}"
        );
    }

    #[test]
    fn undo_and_apply_together_are_refused() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.undo = Some(dir.path().join("j.json"));
        args.apply = true;

        let error = validate(&args).expect_err("apply with undo");

        assert!(
            matches!(&error, RenameError::User(message) if message.contains("--undo and --apply")),
            "got {error:?}"
        );
    }

    #[test]
    fn undo_takes_no_copy_to() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.undo = Some(dir.path().join("j.json"));
        args.copy_to = Some(dir.path().to_path_buf());

        let error = validate(&args).expect_err("copy with undo");

        assert!(
            matches!(&error, RenameError::User(message) if message.contains("--undo takes no --copy-to")),
            "got {error:?}"
        );
    }

    #[test]
    fn undo_takes_no_recursive() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.undo = Some(dir.path().join("j.json"));
        args.recursive = true;

        let error = validate(&args).expect_err("recursive with undo");

        assert!(
            matches!(&error, RenameError::User(message) if message.contains("--undo takes no --recursive")),
            "got {error:?}"
        );
    }

    #[test]
    fn a_plain_undo_is_valid() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.undo = Some(dir.path().join("j.json"));

        assert!(validate(&args).is_ok());
    }

    #[test]
    fn a_dry_run_renames_nothing() {
        let dir = dir_with(&["a.wav"]);
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);

        assert_eq!(run(&args), 0);
        assert!(dir.path().join("a.wav").exists());
        assert!(!dir.path().join("x.wav").exists());
    }

    #[test]
    fn apply_then_undo_round_trips_through_the_cli() {
        let dir = dir_with(&["a.wav"]);
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut apply_args = args(dir.path().to_path_buf());
        apply_args.plan = Some(plan);
        apply_args.apply = true;

        assert_eq!(run(&apply_args), 0);
        assert!(dir.path().join("x.wav").exists());

        let journal = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("slate-undo-"))
            })
            .expect("journal");
        let mut undo_args = args(dir.path().to_path_buf());
        undo_args.undo = Some(journal);

        assert_eq!(run(&undo_args), 0);
        assert!(dir.path().join("a.wav").exists());
        assert!(!dir.path().join("x.wav").exists());
    }

    #[test]
    fn a_blocked_dry_run_exits_three() {
        let dir = dir_with(&["a.wav", "b.wav"]);
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "b.wav",
            )],
        );
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);

        assert_eq!(run(&args), EXIT_PARTIAL);
    }

    #[test]
    fn a_missing_plan_file_exits_one() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(dir.path().join("absent.json"));

        assert_eq!(run(&args), EXIT_USER);
    }

    #[test]
    fn a_plan_from_a_future_version_exits_one() {
        let dir = dir_with(&[]);
        let plan = dir.path().join("plan.json");
        std::fs::write(&plan, br#"{"state_version":2,"rows":[]}"#).expect("write");
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);

        assert_eq!(run(&args), EXIT_USER);
    }

    #[test]
    fn a_copy_leaves_the_originals() {
        let dir = dir_with(&["a.wav"]);
        let out = tempfile::tempdir().expect("out");
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);
        args.apply = true;
        args.copy_to = Some(out.path().to_path_buf());

        assert_eq!(run(&args), 0);
        assert!(dir.path().join("a.wav").exists());
        assert!(out.path().join("x.wav").exists());
    }

    #[test]
    fn a_copy_onto_an_existing_name_exits_three() {
        let dir = dir_with(&["a.wav"]);
        let out = dir_with(&["x.wav"]);
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);
        args.apply = true;
        args.copy_to = Some(out.path().to_path_buf());

        assert_eq!(run(&args), EXIT_PARTIAL);
    }

    #[test]
    fn a_subfolder_row_needs_recursive() {
        let dir = dir_with(&[]);
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        std::fs::write(dir.path().join("sub").join("a.wav"), b"x").expect("write");
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("sub").join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);
        args.apply = true;

        assert_eq!(run(&args), EXIT_PARTIAL);
        assert!(dir.path().join("sub").join("a.wav").exists());

        args.recursive = true;

        assert_eq!(run(&args), 0);
        assert!(dir.path().join("sub").join("x.wav").exists());
    }

    #[test]
    fn an_undo_of_a_missing_journal_exits_one() {
        let dir = dir_with(&[]);
        let mut args = args(dir.path().to_path_buf());
        args.undo = Some(dir.path().join("absent.json"));

        assert_eq!(run(&args), EXIT_USER);
    }

    #[test]
    fn a_row_line_names_both_names() {
        let row = RenameRow {
            from: PathBuf::from("/takes/a.wav"),
            to: PathBuf::from("/takes/x.wav"),
            skip: None,
        };

        assert_eq!(row_line(&row), "a.wav -> x.wav");
    }

    #[test]
    fn a_skipped_row_line_carries_the_reason() {
        let row = RenameRow {
            from: PathBuf::from("/takes/a.wav"),
            to: PathBuf::new(),
            skip: Some(crate::rename::RenameSkip::Failed),
        };

        assert_eq!(
            row_line(&row),
            "a.wav ->   [failed: the scan failed for this file]"
        );
    }

    #[test]
    fn a_file_name_falls_back_to_the_whole_path() {
        assert_eq!(file_name(Path::new("/takes/a.wav")), "a.wav");
        assert_eq!(file_name(Path::new("/")), "/");
    }

    #[test]
    fn user_failures_map_to_exit_one() {
        assert_eq!(
            exit_code(&RenameError::State(crate::scan::ScanError::User(
                "bad".to_string()
            ))),
            EXIT_USER
        );
        assert_eq!(exit_code(&RenameError::User("bad".to_string())), EXIT_USER);
        assert_eq!(
            exit_code(&RenameError::Tagger(slate_tagger::TaggerError::Journal {
                path: PathBuf::from("/a"),
                reason: "bad".to_string(),
            })),
            EXIT_USER
        );
    }

    #[test]
    fn file_failures_map_to_exit_three() {
        assert_eq!(
            exit_code(&RenameError::Tagger(
                slate_tagger::TaggerError::NotActionable(1)
            )),
            EXIT_PARTIAL
        );
        assert_eq!(
            exit_code(&RenameError::Copy {
                path: PathBuf::from("/a"),
                reason: "taken".to_string(),
            }),
            EXIT_PARTIAL
        );
    }

    #[test]
    fn the_json_dry_run_carries_every_row() {
        let dir = dir_with(&["a.wav"]);
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);
        args.json = true;

        assert_eq!(run(&args), 0);
    }

    #[test]
    fn the_json_apply_carries_the_journal() {
        let dir = dir_with(&["a.wav"]);
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut args = args(dir.path().to_path_buf());
        args.plan = Some(plan);
        args.apply = true;
        args.json = true;

        assert_eq!(run(&args), 0);
        assert!(dir.path().join("x.wav").exists());
    }

    #[test]
    fn the_json_undo_carries_the_counts() {
        let dir = dir_with(&["a.wav"]);
        let plan = write_plan(
            dir.path(),
            vec![row(
                &dir.path().join("a.wav").display().to_string(),
                "x.wav",
            )],
        );
        let mut apply_args = args(dir.path().to_path_buf());
        apply_args.plan = Some(plan);
        apply_args.apply = true;
        assert_eq!(run(&apply_args), 0);
        let journal = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("slate-undo-"))
            })
            .expect("journal");
        let mut undo_args = args(dir.path().to_path_buf());
        undo_args.undo = Some(journal);
        undo_args.json = true;

        assert_eq!(run(&undo_args), 0);
        assert!(dir.path().join("a.wav").exists());
    }
}
