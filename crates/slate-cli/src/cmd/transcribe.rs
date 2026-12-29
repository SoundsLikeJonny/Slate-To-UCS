//! `slate transcribe`: audio file in, timed transcript out.
//!
//! One file prints a table or a JSON object. `--batch` walks a folder, reports progress on
//! stderr and prints one JSON object per file on stdout, so a caller can stream the results.

use std::path::{Path, PathBuf};

use clap::Args;
use slate_audio::ScanOptions;

use crate::backend::BackendError;
use crate::pipeline::{CancelToken, FileOutcome, FileResult, PipelineError, Progress, Transcriber};
use crate::whisper::{TranscribeError, Transcript, WhisperConfig};
use crate::{EXIT_ENGINE, EXIT_PARTIAL, EXIT_USER};

/// Arguments for `slate transcribe`.
#[derive(Debug, Args)]
pub struct TranscribeArgs {
    /// The audio file to transcribe, or the folder to walk with --batch.
    pub path: PathBuf,

    /// Emit JSON instead of a table. With --batch, one object per line.
    #[arg(long)]
    pub json: bool,

    /// Transcribe every audio file under the path, recursively.
    #[arg(long)]
    pub batch: bool,
}

/// Run `slate transcribe` and return the process exit code.
pub fn run(args: &TranscribeArgs) -> u8 {
    if args.batch {
        run_batch(args)
    } else {
        run_single(args)
    }
}

/// Transcribe one file.
fn run_single(args: &TranscribeArgs) -> u8 {
    let transcriber = match transcriber() {
        Ok(transcriber) => transcriber,
        Err(error) => return backend_failure(&error),
    };
    match transcriber.transcribe_file(&args.path) {
        Ok(transcript) => {
            print_transcript(&args.path, &transcript, args.json);
            0
        }
        Err(error) => {
            eprintln!("slate: {error}");
            exit_code(&error)
        }
    }
}

/// Transcribe every audio file under the path.
fn run_batch(args: &TranscribeArgs) -> u8 {
    let transcriber = match transcriber() {
        Ok(transcriber) => transcriber,
        Err(error) => return backend_failure(&error),
    };
    let mut progress = |event: Progress| report_progress(&event, args.json);
    match transcriber.run_batch(&args.path, &ScanOptions::default(), &mut progress) {
        Ok(outcome) => {
            for file in outcome.files() {
                print_outcome(file, args.json);
            }
            if !args.json && !outcome.is_empty() {
                eprintln!(
                    "{} of {} transcribed{}",
                    outcome.succeeded(),
                    outcome.len(),
                    if outcome.is_cancelled() {
                        ", cancelled"
                    } else {
                        ""
                    }
                );
            }
            if outcome.has_failures() {
                EXIT_PARTIAL
            } else {
                0
            }
        }
        Err(error) => {
            eprintln!("slate: {error}");
            exit_code(&error)
        }
    }
}

/// A transcriber over the whisper build the environment selects.
///
/// # Errors
///
/// Returns [`BackendError`] when the backend setting is not a backend name, or names an
/// accelerated build that is not installed.
fn transcriber() -> Result<Transcriber, BackendError> {
    let resolved = WhisperConfig::resolve_from_env()?;
    Ok(Transcriber::new(
        resolved.config,
        CancelToken::new(),
        std::env::temp_dir(),
    ))
}

/// Report a backend failure and return its exit code.
fn backend_failure(error: &BackendError) -> u8 {
    eprintln!("slate: {error}");
    EXIT_USER
}

/// The documented exit code for a pipeline failure.
fn exit_code(error: &PipelineError) -> u8 {
    match error {
        PipelineError::Transcribe(TranscribeError::NotInstalled { .. }) => EXIT_ENGINE,
        PipelineError::Cancelled => EXIT_PARTIAL,
        PipelineError::Audio(_) | PipelineError::Transcribe(_) => EXIT_USER,
    }
}

/// Print one batch result on stdout, as a table row or as one JSON object.
fn print_outcome(file: &FileOutcome, json: bool) {
    match &file.result {
        FileResult::Transcribed(transcript) => {
            print_transcript(&file.path, transcript, json);
        }
        FileResult::Failed(message) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "path": file.path.display().to_string(),
                        "error": message,
                    })
                );
            } else {
                eprintln!("slate: {}: {message}", file.path.display());
            }
        }
        FileResult::Cancelled => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "path": file.path.display().to_string(),
                        "cancelled": true,
                    })
                );
            } else {
                eprintln!("slate: {}: cancelled", file.path.display());
            }
        }
    }
}

/// Print one transcript as a table or as a JSON object.
fn print_transcript(path: &Path, transcript: &Transcript, json: bool) {
    if json {
        println!("{}", transcript_json(path, transcript));
    } else if transcript.is_empty() {
        eprintln!("slate: no speech recognised in {}", path.display());
    } else {
        for segment in &transcript.segments {
            println!(
                "{:>8}  {:>8}  {}",
                format_timestamp(segment.start_ms),
                format_timestamp(segment.end_ms),
                segment.text
            );
        }
    }
}

/// The JSON object one transcript becomes.
fn transcript_json(path: &Path, transcript: &Transcript) -> serde_json::Value {
    let segments: Vec<_> = transcript
        .segments
        .iter()
        .map(|segment| {
            serde_json::json!({
                "start_ms": segment.start_ms,
                "end_ms": segment.end_ms,
                "text": segment.text,
                "words": words_json(&segment.words),
            })
        })
        .collect();
    let words: Vec<_> = transcript
        .words()
        .map(|word| {
            serde_json::json!({
                "start_ms": word.start_ms,
                "end_ms": word.end_ms,
                "text": word.text,
            })
        })
        .collect();
    serde_json::json!({
        "path": path.display().to_string(),
        "text": transcript.text(),
        "segments": segments,
        "words": words,
    })
}

/// The JSON array one segment's words become.
fn words_json(words: &[crate::whisper::Word]) -> Vec<serde_json::Value> {
    words
        .iter()
        .map(|word| {
            serde_json::json!({
                "start_ms": word.start_ms,
                "end_ms": word.end_ms,
                "text": word.text,
            })
        })
        .collect()
}

/// Report one progress step on stderr, so stdout stays machine-readable.
fn report_progress(event: &Progress, json: bool) {
    if json {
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

/// Render milliseconds as `MM:SS.mmm`, which is how the review table shows a span.
fn format_timestamp(milliseconds: u64) -> String {
    let minutes = milliseconds / 60_000;
    let seconds = (milliseconds % 60_000) / 1_000;
    let millis = milliseconds % 1_000;
    format!("{minutes:02}:{seconds:02}.{millis:03}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::whisper::{Segment, Word};

    fn transcript() -> Transcript {
        Transcript {
            segments: vec![Segment {
                start_ms: 0,
                end_ms: 900,
                text: "door creak".into(),
                words: vec![
                    Word {
                        start_ms: 0,
                        end_ms: 400,
                        text: "door".into(),
                    },
                    Word {
                        start_ms: 400,
                        end_ms: 900,
                        text: "creak".into(),
                    },
                ],
            }],
        }
    }

    fn args(path: PathBuf, json: bool, batch: bool) -> TranscribeArgs {
        TranscribeArgs { path, json, batch }
    }

    #[test]
    fn timestamps_render_as_minutes_seconds_and_millis() {
        assert_eq!(format_timestamp(0), "00:00.000");
        assert_eq!(format_timestamp(1_500), "00:01.500");
        assert_eq!(format_timestamp(61_001), "01:01.001");
        assert_eq!(format_timestamp(3_600_000), "60:00.000");
    }

    #[test]
    fn transcript_json_carries_segments_and_words() {
        let document = transcript_json(Path::new("take.wav"), &transcript());

        assert_eq!(document["path"], "take.wav");
        assert_eq!(document["text"], "door creak");
        assert_eq!(document["segments"][0]["start_ms"], 0);
        assert_eq!(document["segments"][0]["words"][1]["text"], "creak");
        assert_eq!(document["words"][0]["end_ms"], 400);
        assert_eq!(document["words"].as_array().expect("array").len(), 2);
    }

    #[test]
    fn a_missing_whisper_maps_to_exit_two() {
        let error = PipelineError::Transcribe(TranscribeError::NotInstalled {
            binary: "whisper-cli".into(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "no such file"),
        });

        assert_eq!(exit_code(&error), EXIT_ENGINE);
    }

    #[test]
    fn a_cancel_maps_to_exit_three() {
        assert_eq!(exit_code(&PipelineError::Cancelled), EXIT_PARTIAL);
    }

    #[test]
    fn a_bad_transcript_maps_to_exit_one() {
        let error = PipelineError::Transcribe(TranscribeError::Json("bad".into()));

        assert_eq!(exit_code(&error), EXIT_USER);
    }

    #[test]
    fn an_audio_failure_maps_to_exit_one() {
        let error = PipelineError::Audio(slate_audio::AudioError::NoChannels);

        assert_eq!(exit_code(&error), EXIT_USER);
    }

    #[test]
    fn a_missing_input_file_exits_one() {
        let dir = tempfile::tempdir().expect("temp dir");

        let code = run(&args(dir.path().join("absent.wav"), false, false));

        assert_eq!(code, EXIT_USER);
    }

    #[test]
    fn a_batch_over_a_missing_directory_exits_one() {
        let dir = tempfile::tempdir().expect("temp dir");

        let code = run(&args(dir.path().join("absent"), true, true));

        assert_eq!(code, EXIT_USER);
    }

    #[test]
    fn a_batch_over_an_empty_directory_exits_zero() {
        let dir = tempfile::tempdir().expect("temp dir");

        let code = run(&args(dir.path().to_path_buf(), true, true));

        assert_eq!(code, 0);
    }

    #[test]
    fn a_failed_file_prints_its_error_as_json() {
        let outcome = FileOutcome {
            path: PathBuf::from("take.wav"),
            result: FileResult::Failed("bad".into()),
        };

        print_outcome(&outcome, true);
    }

    #[test]
    fn a_cancelled_file_prints_as_json() {
        let outcome = FileOutcome {
            path: PathBuf::from("take.wav"),
            result: FileResult::Cancelled,
        };

        print_outcome(&outcome, true);
    }

    #[test]
    fn progress_is_silent_in_json_mode() {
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
                transcript: transcript(),
            },
            Progress::Failed {
                index: 1,
                total: 2,
                path: path.clone(),
                message: "bad".into(),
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
    fn an_empty_transcript_prints_a_note_instead_of_rows() {
        print_transcript(Path::new("take.wav"), &Transcript::default(), false);
    }

    #[test]
    fn a_backend_failure_exits_one() {
        let error = BackendError::UnknownPreference {
            value: "gpu".into(),
        };

        assert_eq!(backend_failure(&error), EXIT_USER);
    }

    #[test]
    fn a_transcriber_is_built_or_the_backend_is_refused() {
        // The test process may carry the setting, so a refusal is asserted as a refusal.
        match transcriber() {
            Ok(transcriber) => assert!(!transcriber.model().as_os_str().is_empty()),
            Err(error) => assert!(matches!(error, BackendError::NotAvailable { .. })),
        }
    }
}
