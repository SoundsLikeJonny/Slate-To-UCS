//! `slate scan`: a folder in, a plan of predictions out.
//!
//! The command walks the folder, transcribes every audio file, predicts a CatID for each
//! transcript and prints one row per file as a table, as JSON or as CSV. `--creator` and
//! `--source` fill the two ID blocks of the planned filename, `--limit` caps how many files
//! one run reaches, and `--resume` skips every file the state file already records, keyed on
//! path, modification time, size and the whisper model. `--clear-cache` removes that state
//! file and exits without scanning.
//!
//! Exit codes:
//!
//! | code | meaning |
//! |---|---|
//! | 0 | every file was predicted |
//! | 1 | user error: bad arguments, a missing folder, an unreadable state file, an unwritable output |
//! | 2 | the engine is unavailable, unhealthy or answered a batch with the wrong number of predictions, or whisper is not installed |
//! | 3 | the run finished with at least one file failed |

use std::path::{Path, PathBuf};

use clap::Args;
use slate_engine::Engine;

use crate::pipeline::{CancelToken, Progress, Transcriber};
use crate::scan::{
    clear_state, run_scan, state_path, write_state, ScanError, ScanOutcome, ScanRequest, ScanRow,
    ScanState, STATE_VERSION,
};
use crate::whisper::WhisperConfig;
use crate::{EXIT_ENGINE, EXIT_PARTIAL, EXIT_USER};

/// The CSV columns, in the order they are written.
const CSV_COLUMNS: [&str; 10] = [
    "path",
    "modified_ms",
    "size",
    "transcript",
    "cat_id",
    "decision",
    "confidence",
    "filename",
    "keywords",
    "error",
];

/// Arguments for `slate scan`.
#[derive(Debug, Args)]
pub struct ScanArgs {
    /// The folder to scan, recursively.
    pub directory: PathBuf,

    /// Emit JSON instead of a table.
    #[arg(long)]
    pub json: bool,

    /// Emit CSV instead of a table.
    #[arg(long)]
    pub csv: bool,

    /// Creator ID block for the planned filename.
    #[arg(long, value_name = "ID")]
    pub creator: Option<String>,

    /// Source ID block for the planned filename.
    #[arg(long, value_name = "ID")]
    pub source: Option<String>,

    /// Stop after this many files, once resumed files are skipped.
    #[arg(long, value_name = "N")]
    pub limit: Option<usize>,

    /// Skip files the state file already records, keyed on path, modification time, size and
    /// model.
    #[arg(long)]
    pub resume: bool,

    /// Remove the state file for --out and exit without scanning.
    #[arg(long)]
    pub clear_cache: bool,

    /// Write the plan here instead of stdout. Required by --resume and --clear-cache.
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
}

/// Run `slate scan` and return the process exit code.
pub fn run(args: &ScanArgs) -> u8 {
    match scan(args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("slate scan: {error}");
            exit_code(&error)
        }
    }
}

/// Validate the arguments, run the scan and write the plan.
fn scan(args: &ScanArgs) -> Result<u8, ScanError> {
    validate(args)?;
    if args.clear_cache {
        return clear_cache(args);
    }
    let request = request_from(args);
    let engine = Engine::connect_or_spawn()?;
    let resolved =
        WhisperConfig::resolve_from_env().map_err(|error| ScanError::User(error.to_string()))?;
    let transcriber = Transcriber::new(resolved.config, CancelToken::new(), std::env::temp_dir());
    let mut progress = |event: Progress| report_progress(&event, args.json || args.csv);
    let outcome = run_scan(&request, &transcriber, &engine, &mut progress)?;

    write_output(args, &outcome)?;
    if let Some(path) = &request.state {
        write_state(
            path,
            &ScanState::new(outcome.model(), outcome.rows().to_vec()),
        )?;
    }
    if !args.json && !args.csv {
        eprintln!(
            "{} scanned, {} rows, {} skipped, {} failed",
            outcome.scanned(),
            outcome.rows().len(),
            outcome.skipped(),
            outcome.failed()
        );
    }

    let _ = engine.shutdown_if_owned();
    Ok(if outcome.has_failures() {
        EXIT_PARTIAL
    } else {
        0
    })
}

/// Reject an argument combination the command cannot honour, and a folder that is not there.
///
/// The folder is checked before the engine is started, so a typo costs no server spawn.
fn validate(args: &ScanArgs) -> Result<(), ScanError> {
    if args.json && args.csv {
        return Err(ScanError::User(
            "--json and --csv cannot be used together".to_string(),
        ));
    }
    if args.resume && args.out.is_none() {
        return Err(ScanError::User(
            "--resume needs --out, because it skips the files that output already records"
                .to_string(),
        ));
    }
    if args.clear_cache && args.out.is_none() {
        return Err(ScanError::User(
            "--clear-cache needs --out, because the state file is named after it".to_string(),
        ));
    }
    if args.clear_cache && args.resume {
        return Err(ScanError::User(
            "--clear-cache and --resume cannot be used together".to_string(),
        ));
    }
    if !args.directory.is_dir() {
        return Err(ScanError::Audio(slate_audio::AudioError::NotADirectory {
            path: args.directory.display().to_string(),
        }));
    }
    Ok(())
}

/// Build the scan request from the parsed arguments.
fn request_from(args: &ScanArgs) -> ScanRequest {
    ScanRequest {
        directory: args.directory.clone(),
        creator: args.creator.clone(),
        source: args.source.clone(),
        limit: args.limit,
        resume: args.resume,
        state: args.out.as_deref().map(state_path),
    }
}

/// Remove the state file `--out` names and report whether it was there.
fn clear_cache(args: &ScanArgs) -> Result<u8, ScanError> {
    let output = args
        .out
        .as_ref()
        .ok_or_else(|| ScanError::User("--clear-cache needs --out".to_string()))?;
    let path = state_path(output);
    let removed = clear_state(&path)?;
    eprintln!(
        "{} {}",
        if removed {
            "removed"
        } else {
            "no state file at"
        },
        path.display()
    );
    Ok(0)
}

/// Render the plan and write it to the output file or to stdout.
fn write_output(args: &ScanArgs, outcome: &ScanOutcome) -> Result<(), ScanError> {
    let target = args
        .out
        .as_ref()
        .map_or_else(|| "stdout".to_string(), |path| path.display().to_string());
    let rendered = if args.json {
        plan_json(&args.directory, outcome.rows(), &target)?
    } else if args.csv {
        rows_csv(outcome.rows(), &target)?
    } else {
        plan_table(outcome.rows())
    };
    match &args.out {
        Some(path) => std::fs::write(path, rendered).map_err(|error| ScanError::Output {
            path: target,
            reason: error.to_string(),
        }),
        None => {
            print!("{rendered}");
            Ok(())
        }
    }
}

/// Render the plan as a JSON document.
fn plan_json(directory: &Path, rows: &[ScanRow], target: &str) -> Result<String, ScanError> {
    let document = serde_json::json!({
        "state_version": STATE_VERSION,
        "directory": directory.display().to_string(),
        "rows": rows,
    });
    serde_json::to_string_pretty(&document).map_err(|error| ScanError::Output {
        path: target.to_string(),
        reason: error.to_string(),
    })
}

/// Render the plan as CSV, one row per file and a fixed column order.
fn rows_csv(rows: &[ScanRow], target: &str) -> Result<String, ScanError> {
    let mut writer = csv::Writer::from_writer(Vec::new());
    let failed = |error: csv::Error| ScanError::Output {
        path: target.to_string(),
        reason: error.to_string(),
    };
    writer.write_record(CSV_COLUMNS).map_err(failed)?;
    for row in rows {
        let record = vec![
            row.path.clone(),
            row.modified_ms.to_string(),
            row.size.to_string(),
            row.transcript.clone(),
            row.cat_id.clone(),
            row.decision.clone(),
            format!("{:.3}", row.confidence),
            row.filename.clone(),
            row.keywords.join("|"),
            row.error.clone().unwrap_or_default(),
        ];
        writer.write_record(&record).map_err(failed)?;
    }
    let bytes = writer.into_inner().map_err(|error| ScanError::Output {
        path: target.to_string(),
        reason: error.to_string(),
    })?;
    String::from_utf8(bytes).map_err(|error| ScanError::Output {
        path: target.to_string(),
        reason: error.to_string(),
    })
}

/// Render the plan as one line per file.
fn plan_table(rows: &[ScanRow]) -> String {
    let mut out = String::new();
    for row in rows {
        let name = file_name(&row.path);
        match &row.error {
            Some(error) => out.push_str(&format!("{name} -> failed: {error}\n")),
            None => out.push_str(&format!(
                "{name} -> {}  {} {} {:.3}\n",
                row.filename, row.cat_id, row.decision, row.confidence
            )),
        }
    }
    out
}

/// The last component of a path held as a string.
fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(
        || path.to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Report one progress step on stderr, so stdout stays machine-readable.
fn report_progress(event: &Progress, quiet: bool) {
    if quiet {
        return;
    }
    match event {
        Progress::Started { index, total, path } => {
            eprintln!("[{index}/{total}] {}", path.display());
        }
        Progress::Prepared {
            index,
            total,
            path,
            duration_seconds,
            ..
        } => {
            eprintln!(
                "[{index}/{total}] {} prepared {duration_seconds:.2}s",
                path.display()
            );
        }
        Progress::Transcribed {
            index,
            total,
            path,
            transcript,
        } => {
            eprintln!(
                "[{index}/{total}] {} {} words",
                path.display(),
                transcript.word_count()
            );
        }
        Progress::Failed {
            index,
            total,
            path,
            message,
        } => {
            eprintln!("[{index}/{total}] {} failed: {message}", path.display());
        }
        Progress::Cancelled { index, total, path } => {
            eprintln!("[{index}/{total}] {} cancelled", path.display());
        }
    }
}

/// Map a scan error to the documented exit code.
fn exit_code(error: &ScanError) -> u8 {
    match error {
        ScanError::Engine(_) | ScanError::Whisper(_) | ScanError::PredictionCount { .. } => {
            EXIT_ENGINE
        }
        ScanError::Audio(_)
        | ScanError::State { .. }
        | ScanError::Metadata { .. }
        | ScanError::Output { .. }
        | ScanError::User(_) => EXIT_USER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::read_state;

    fn args(directory: PathBuf) -> ScanArgs {
        ScanArgs {
            directory,
            json: false,
            csv: false,
            creator: None,
            source: None,
            limit: None,
            resume: false,
            clear_cache: false,
            out: None,
        }
    }

    fn row(path: &str) -> ScanRow {
        ScanRow {
            path: path.to_string(),
            modified_ms: 1_700_000_000_000,
            size: 1_600,
            transcript: "door creak".to_string(),
            cat_id: "DOORCreak".to_string(),
            decision: "confident".to_string(),
            confidence: 0.71,
            filename: "DOORCreak_Door Creak_NONE_NONE.wav".to_string(),
            keywords: vec!["Door".to_string(), "Creak".to_string()],
            error: None,
        }
    }

    #[test]
    fn json_and_csv_together_are_a_user_error() {
        let mut args = args(PathBuf::from("/tmp"));
        args.json = true;
        args.csv = true;

        let error = validate(&args).expect_err("conflict");

        assert!(
            matches!(&error, ScanError::User(message) if message.contains("--json and --csv")),
            "got {error:?}"
        );
    }

    #[test]
    fn resume_without_an_output_is_a_user_error() {
        let mut args = args(PathBuf::from("/tmp"));
        args.resume = true;

        let error = validate(&args).expect_err("no output");

        assert!(
            matches!(&error, ScanError::User(message) if message.contains("--resume needs --out")),
            "got {error:?}"
        );
    }

    #[test]
    fn a_plain_request_is_valid() {
        let dir = tempfile::tempdir().expect("temp dir");

        assert!(validate(&args(dir.path().to_path_buf())).is_ok());
    }

    #[test]
    fn a_missing_directory_is_refused_before_the_engine_starts() {
        let dir = tempfile::tempdir().expect("temp dir");

        let error = validate(&args(dir.path().join("absent"))).expect_err("missing directory");

        assert!(
            matches!(
                error,
                ScanError::Audio(slate_audio::AudioError::NotADirectory { .. })
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn the_request_carries_the_ids_the_limit_and_the_state_path() {
        let mut args = args(PathBuf::from("/takes"));
        args.creator = Some("MKH416".to_string());
        args.source = Some("Thieves".to_string());
        args.limit = Some(5);
        args.resume = true;
        args.out = Some(PathBuf::from("/tmp/plan.csv"));

        let request = request_from(&args);

        assert_eq!(request.directory, PathBuf::from("/takes"));
        assert_eq!(request.creator.as_deref(), Some("MKH416"));
        assert_eq!(request.source.as_deref(), Some("Thieves"));
        assert_eq!(request.limit, Some(5));
        assert!(request.resume);
        assert_eq!(request.state, Some(PathBuf::from("/tmp/plan.state.json")));
    }

    #[test]
    fn a_request_without_an_output_has_no_state_path() {
        assert!(request_from(&args(PathBuf::from("/takes"))).state.is_none());
    }

    #[test]
    fn the_table_names_the_file_and_its_planned_name() {
        let rendered = plan_table(&[row("/takes/a.wav")]);

        assert!(rendered.contains("a.wav -> DOORCreak_Door Creak_NONE_NONE.wav"));
        assert!(rendered.contains("DOORCreak confident 0.710"));
    }

    #[test]
    fn the_table_marks_a_failed_row() {
        let failed = ScanRow {
            error: Some("bad audio".to_string()),
            ..row("/takes/a.wav")
        };

        let rendered = plan_table(&[failed]);

        assert_eq!(rendered, "a.wav -> failed: bad audio\n");
    }

    #[test]
    fn the_table_of_nothing_is_empty() {
        assert!(plan_table(&[]).is_empty());
    }

    #[test]
    fn the_json_document_carries_the_version_the_directory_and_the_rows() {
        let rendered =
            plan_json(Path::new("/takes"), &[row("/takes/a.wav")], "stdout").expect("json");
        let document: serde_json::Value = serde_json::from_str(&rendered).expect("parsed");

        assert_eq!(document["state_version"], STATE_VERSION);
        assert_eq!(document["directory"], "/takes");
        assert_eq!(document["rows"][0]["cat_id"], "DOORCreak");
        assert_eq!(document["rows"][0]["keywords"][1], "Creak");
    }

    #[test]
    fn the_json_document_of_nothing_has_an_empty_row_list() {
        let rendered = plan_json(Path::new("/takes"), &[], "stdout").expect("json");
        let document: serde_json::Value = serde_json::from_str(&rendered).expect("parsed");

        assert_eq!(document["rows"].as_array().expect("array").len(), 0);
    }

    #[test]
    fn the_csv_has_a_header_and_one_row_per_file() {
        let rendered = rows_csv(&[row("/takes/a.wav")], "stdout").expect("csv");
        let mut lines = rendered.lines();

        assert_eq!(lines.next(), Some(CSV_COLUMNS.join(",").as_str()));
        let first = lines.next().expect("row");
        assert!(first.starts_with("/takes/a.wav,1700000000000,1600,door creak,DOORCreak"));
        assert!(first.contains("Door|Creak"));
        assert_eq!(lines.count(), 0);
    }

    #[test]
    fn the_csv_quotes_a_transcript_with_a_comma() {
        let row = ScanRow {
            transcript: "door creak, slow".to_string(),
            ..row("/takes/a.wav")
        };

        let rendered = rows_csv(&[row], "stdout").expect("csv");

        assert!(rendered.contains("\"door creak, slow\""), "got {rendered}");
    }

    #[test]
    fn the_csv_of_nothing_is_just_the_header() {
        let rendered = rows_csv(&[], "stdout").expect("csv");

        assert_eq!(rendered.lines().count(), 1);
    }

    #[test]
    fn the_csv_carries_a_failure_in_its_own_column() {
        let failed = ScanRow {
            error: Some("bad audio".to_string()),
            ..row("/takes/a.wav")
        };

        let rendered = rows_csv(&[failed], "stdout").expect("csv");

        assert!(rendered.contains("bad audio"));
    }

    #[test]
    fn a_file_name_is_the_last_component() {
        assert_eq!(file_name("/takes/a.wav"), "a.wav");
        assert_eq!(file_name("a.wav"), "a.wav");
    }

    #[test]
    fn every_progress_step_renders_in_human_mode() {
        let path = PathBuf::from("take.wav");
        let steps = [
            Progress::Started {
                index: 1,
                total: 2,
                path: path.clone(),
            },
            Progress::Prepared {
                index: 1,
                total: 2,
                path: path.clone(),
                frames: 16_000,
                duration_seconds: 1.0,
            },
            Progress::Transcribed {
                index: 1,
                total: 2,
                path: path.clone(),
                transcript: crate::whisper::Transcript::default(),
            },
            Progress::Failed {
                index: 1,
                total: 2,
                path: path.clone(),
                message: "bad".to_string(),
            },
            Progress::Cancelled {
                index: 1,
                total: 2,
                path,
            },
        ];

        for step in &steps {
            report_progress(step, false);
        }
    }

    #[test]
    fn progress_is_silent_when_the_output_is_machine_readable() {
        report_progress(
            &Progress::Started {
                index: 1,
                total: 1,
                path: PathBuf::from("take.wav"),
            },
            true,
        );
    }

    #[test]
    fn engine_and_whisper_failures_map_to_exit_two() {
        assert_eq!(
            exit_code(&ScanError::Engine(slate_engine::EngineError::Transport(
                "x".to_string()
            ))),
            EXIT_ENGINE
        );
        assert_eq!(
            exit_code(&ScanError::Whisper(
                crate::whisper::TranscribeError::ExitStatus("1".to_string())
            )),
            EXIT_ENGINE
        );
        assert_eq!(
            exit_code(&ScanError::PredictionCount {
                expected: 2,
                found: 1
            }),
            EXIT_ENGINE
        );
    }

    #[test]
    fn user_failures_map_to_exit_one() {
        assert_eq!(
            exit_code(&ScanError::Audio(slate_audio::AudioError::NoChannels)),
            EXIT_USER
        );
        assert_eq!(
            exit_code(&ScanError::State {
                path: "p".to_string(),
                reason: "r".to_string()
            }),
            EXIT_USER
        );
        assert_eq!(
            exit_code(&ScanError::Metadata {
                path: "p".to_string(),
                reason: "r".to_string()
            }),
            EXIT_USER
        );
        assert_eq!(
            exit_code(&ScanError::Output {
                path: "p".to_string(),
                reason: "r".to_string()
            }),
            EXIT_USER
        );
        assert_eq!(exit_code(&ScanError::User("bad".to_string())), EXIT_USER);
    }

    #[test]
    fn a_missing_directory_exits_one() {
        let dir = tempfile::tempdir().expect("temp dir");

        let code = run(&args(dir.path().join("absent")));

        assert_eq!(code, EXIT_USER);
    }

    #[test]
    fn an_unwritable_output_exits_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let outcome = ScanOutcome::default();
        let mut args = args(dir.path().to_path_buf());
        args.out = Some(dir.path().join("absent").join("plan.json"));

        let error = write_output(&args, &outcome).expect_err("missing directory");

        assert!(matches!(error, ScanError::Output { .. }), "got {error:?}");
    }

    #[test]
    fn the_output_file_receives_the_plan() {
        let dir = tempfile::tempdir().expect("temp dir");
        let outcome = ScanOutcome::default();
        let mut args = args(dir.path().to_path_buf());
        args.json = true;
        args.out = Some(dir.path().join("plan.json"));

        write_output(&args, &outcome).expect("written");

        let text = std::fs::read_to_string(dir.path().join("plan.json")).expect("read");
        assert!(text.contains("\"state_version\""));
    }

    #[test]
    fn a_state_file_is_read_back_by_the_command() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = state_path(&dir.path().join("plan.csv"));
        write_state(
            &path,
            &ScanState::new("models/ggml-base.en.bin", vec![row("/takes/a.wav")]),
        )
        .expect("write");

        let state = read_state(&path).expect("read").expect("present");

        assert_eq!(state.rows.len(), 1);
        assert_eq!(state.model, "models/ggml-base.en.bin");
    }

    #[test]
    fn clear_cache_without_an_output_is_a_user_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut args = args(dir.path().to_path_buf());
        args.clear_cache = true;

        let error = validate(&args).expect_err("no output");

        assert!(
            matches!(&error, ScanError::User(message) if message.contains("--clear-cache needs --out")),
            "got {error:?}"
        );
    }

    #[test]
    fn clear_cache_with_resume_is_a_user_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut args = args(dir.path().to_path_buf());
        args.clear_cache = true;
        args.resume = true;
        args.out = Some(dir.path().join("plan.json"));

        let error = validate(&args).expect_err("conflict");

        assert!(
            matches!(&error, ScanError::User(message) if message.contains("cannot be used together")),
            "got {error:?}"
        );
    }

    #[test]
    fn clear_cache_removes_the_state_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = state_path(&dir.path().join("plan.json"));
        write_state(&path, &ScanState::new("base.en", vec![row("/takes/a.wav")])).expect("write");
        let mut args = args(dir.path().to_path_buf());
        args.clear_cache = true;
        args.out = Some(dir.path().join("plan.json"));

        let code = scan(&args).expect("cleared");

        assert_eq!(code, 0);
        assert!(!path.exists(), "{} must be gone", path.display());
    }

    #[test]
    fn clear_cache_of_a_folder_with_no_state_is_still_success() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut args = args(dir.path().to_path_buf());
        args.clear_cache = true;
        args.out = Some(dir.path().join("plan.json"));

        let code = scan(&args).expect("cleared");

        assert_eq!(code, 0);
    }

    #[test]
    fn clear_cache_without_an_output_is_refused_by_the_action_too() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut args = args(dir.path().to_path_buf());
        args.clear_cache = true;

        let error = clear_cache(&args).expect_err("no output");

        assert!(matches!(error, ScanError::User(_)), "got {error:?}");
    }
}
