//! The `slate` command line interface.
//!
//! Exit codes are part of the contract:
//!
//! | code | meaning |
//! |---|---|
//! | 0 | success |
//! | 1 | user error: bad arguments, unknown CatID |
//! | 2 | the engine is unavailable or unhealthy |
//! | 3 | a batch completed with some items failed |

#![deny(missing_docs)]
// A binary crate has no public API, so `unreachable_pub` cannot mean anything here.
#![allow(unreachable_pub)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod backend;
mod cmd;
mod output;
mod pipeline;
mod rename;
mod scan;
mod whisper;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Exit code for a user error.
pub const EXIT_USER: u8 = 1;
/// Exit code for an unavailable engine.
pub const EXIT_ENGINE: u8 = 2;
/// Exit code for a partially failed batch.
pub const EXIT_PARTIAL: u8 = 3;

/// Turn the slates from your recordings into UCS filenames and metadata.
#[derive(Debug, Parser)]
#[command(name = "slate", version, about, long_about = None)]
pub struct Cli {
    /// The subcommand to run.
    #[command(subcommand)]
    pub command: Command,
}

/// The available subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Predict a CatID, filename and keywords for one or more descriptions.
    Predict(cmd::predict::PredictArgs),
    /// Scan a folder, transcribe every file, predict and emit a plan.
    ///
    /// Exit codes:
    ///
    /// | code | meaning |
    /// |---|---|
    /// | 0 | every file was predicted |
    /// | 1 | user error: bad arguments, a missing folder, an unreadable state file, an unwritable output |
    /// | 2 | the engine is unavailable, unhealthy or answered a batch with the wrong number of predictions, or whisper is not installed |
    /// | 3 | the run finished with at least one file failed |
    #[command(verbatim_doc_comment)]
    Scan(cmd::scan::ScanArgs),
    /// Apply the names a scan plan predicted.
    ///
    /// Exit codes:
    ///
    /// | code | meaning |
    /// |---|---|
    /// | 0 | every row was renamed, copied, or would be |
    /// | 1 | user error: bad arguments, a missing or unreadable plan, a missing directory, a journal that is not a journal |
    /// | 2 | never returned by this command; the engine is not used |
    /// | 3 | at least one row was skipped, blocked or failed |
    #[command(verbatim_doc_comment)]
    Rename(cmd::rename::RenameArgs),
    /// Transcribe an audio file to timed text with Whisper.
    Transcribe(cmd::transcribe::TranscribeArgs),
    /// Plan, apply or undo renames of slate files.
    Tag(cmd::tag::TagArgs),
    /// Report engine, model and integration health.
    Doctor,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    ExitCode::from(dispatch(&cli))
}

/// Run the parsed command and return its exit code.
fn dispatch(cli: &Cli) -> u8 {
    match &cli.command {
        Command::Predict(args) => cmd::predict::run(args),
        Command::Scan(args) => cmd::scan::run(args),
        Command::Rename(args) => cmd::rename::run(args),
        Command::Transcribe(args) => cmd::transcribe::run(args),
        Command::Tag(args) => cmd::tag::run(args),
        Command::Doctor => cmd::doctor::run(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_predict_with_a_description() {
        let cli = Cli::try_parse_from(["slate", "predict", "door creak"]).expect("parsed");

        match cli.command {
            Command::Predict(args) => assert_eq!(args.texts, vec!["door creak".to_string()]),
            other => panic!("expected predict, got {other:?}"),
        }
    }

    #[test]
    fn parses_scan_with_a_directory() {
        let cli = Cli::try_parse_from(["slate", "scan", "takes"]).expect("parsed");

        match cli.command {
            Command::Scan(args) => {
                assert_eq!(args.directory, std::path::PathBuf::from("takes"));
                assert!(!args.json);
                assert!(!args.csv);
                assert!(!args.resume);
                assert!(!args.clear_cache);
                assert!(args.out.is_none());
            }
            other => panic!("expected scan, got {other:?}"),
        }
    }

    #[test]
    fn parses_scan_with_clear_cache() {
        let cli =
            Cli::try_parse_from(["slate", "scan", "takes", "--clear-cache", "--out", "p.json"])
                .expect("parsed");

        match cli.command {
            Command::Scan(args) => {
                assert!(args.clear_cache);
                assert!(!args.resume);
                assert_eq!(args.out, Some(std::path::PathBuf::from("p.json")));
            }
            other => panic!("expected scan, got {other:?}"),
        }
    }

    #[test]
    fn parses_scan_with_every_option() {
        let cli = Cli::try_parse_from([
            "slate",
            "scan",
            "takes",
            "--json",
            "--creator",
            "MKH416",
            "--source",
            "Thieves",
            "--limit",
            "5",
            "--resume",
            "--out",
            "plan.json",
        ])
        .expect("parsed");

        match cli.command {
            Command::Scan(args) => {
                assert!(args.json);
                assert_eq!(args.creator.as_deref(), Some("MKH416"));
                assert_eq!(args.source.as_deref(), Some("Thieves"));
                assert_eq!(args.limit, Some(5));
                assert!(args.resume);
                assert_eq!(args.out, Some(std::path::PathBuf::from("plan.json")));
            }
            other => panic!("expected scan, got {other:?}"),
        }
    }

    #[test]
    fn parses_scan_with_csv() {
        let cli = Cli::try_parse_from(["slate", "scan", "takes", "--csv"]).expect("parsed");

        match cli.command {
            Command::Scan(args) => assert!(args.csv),
            other => panic!("expected scan, got {other:?}"),
        }
    }

    #[test]
    fn scan_requires_a_directory() {
        let err = Cli::try_parse_from(["slate", "scan"]).expect_err("rejected");

        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn parses_rename_with_a_directory() {
        let cli = Cli::try_parse_from(["slate", "rename", "takes"]).expect("parsed");

        match cli.command {
            Command::Rename(args) => {
                assert_eq!(args.directory, std::path::PathBuf::from("takes"));
                assert!(args.plan.is_none());
                assert!(!args.apply);
                assert!(args.undo.is_none());
                assert!(args.copy_to.is_none());
                assert!(!args.recursive);
                assert!(!args.json);
            }
            other => panic!("expected rename, got {other:?}"),
        }
    }

    #[test]
    fn parses_rename_with_every_option() {
        let cli = Cli::try_parse_from([
            "slate",
            "rename",
            "takes",
            "--plan",
            "plan.json",
            "--apply",
            "--copy-to",
            "out",
            "--recursive",
            "--json",
        ])
        .expect("parsed");

        match cli.command {
            Command::Rename(args) => {
                assert_eq!(args.plan, Some(std::path::PathBuf::from("plan.json")));
                assert!(args.apply);
                assert_eq!(args.copy_to, Some(std::path::PathBuf::from("out")));
                assert!(args.recursive);
                assert!(args.json);
            }
            other => panic!("expected rename, got {other:?}"),
        }
    }

    #[test]
    fn parses_rename_with_undo() {
        let cli =
            Cli::try_parse_from(["slate", "rename", "takes", "--undo", "j.json"]).expect("parsed");

        match cli.command {
            Command::Rename(args) => {
                assert_eq!(args.undo, Some(std::path::PathBuf::from("j.json")));
                assert!(args.plan.is_none());
            }
            other => panic!("expected rename, got {other:?}"),
        }
    }

    #[test]
    fn rename_requires_a_directory() {
        let err = Cli::try_parse_from(["slate", "rename"]).expect_err("rejected");

        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn parses_transcribe_with_a_path() {
        let cli = Cli::try_parse_from(["slate", "transcribe", "take.wav"]).expect("parsed");

        match cli.command {
            Command::Transcribe(args) => {
                assert_eq!(args.path, std::path::PathBuf::from("take.wav"));
                assert!(!args.json);
            }
            other => panic!("expected transcribe, got {other:?}"),
        }
    }

    #[test]
    fn parses_transcribe_with_json() {
        let cli =
            Cli::try_parse_from(["slate", "transcribe", "take.wav", "--json"]).expect("parsed");

        match cli.command {
            Command::Transcribe(args) => assert!(args.json),
            other => panic!("expected transcribe, got {other:?}"),
        }
    }

    #[test]
    fn parses_transcribe_with_batch() {
        let cli = Cli::try_parse_from(["slate", "transcribe", "takes", "--batch", "--json"])
            .expect("parsed");

        match cli.command {
            Command::Transcribe(args) => {
                assert!(args.batch);
                assert!(args.json);
                assert_eq!(args.path, std::path::PathBuf::from("takes"));
            }
            other => panic!("expected transcribe, got {other:?}"),
        }
    }

    #[test]
    fn transcribe_is_not_a_batch_by_default() {
        let cli = Cli::try_parse_from(["slate", "transcribe", "take.wav"]).expect("parsed");

        match cli.command {
            Command::Transcribe(args) => assert!(!args.batch),
            other => panic!("expected transcribe, got {other:?}"),
        }
    }

    #[test]
    fn transcribe_requires_a_path() {
        let err = Cli::try_parse_from(["slate", "transcribe"]).expect_err("rejected");

        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn parses_doctor_without_arguments() {
        let cli = Cli::try_parse_from(["slate", "doctor"]).expect("parsed");

        assert!(matches!(cli.command, Command::Doctor));
    }

    #[test]
    fn rejects_an_unknown_subcommand() {
        let err = Cli::try_parse_from(["slate", "frobnicate"]).expect_err("rejected");

        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn rejects_a_missing_subcommand() {
        let err = Cli::try_parse_from(["slate"]).expect_err("rejected");

        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
    }

    #[test]
    fn exit_codes_are_distinct_and_documented() {
        assert_eq!((EXIT_USER, EXIT_ENGINE, EXIT_PARTIAL), (1, 2, 3));
    }
}
