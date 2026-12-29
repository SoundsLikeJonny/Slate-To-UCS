//! The transcription pipeline: scan, decode, resample, whisper, transcript.
//!
//! One file crosses four stages here. The folder is walked for audio, the container is
//! decoded, the channels are folded to mono and resampled to 16 kHz, and whisper turns the
//! prepared WAV into a transcript with word timings. Each stage is reported through a
//! [`Progress`] callback, and a [`CancelToken`] stops the run between files and inside a
//! running whisper child, which is killed and reaped so no orphan survives.
//!
//! The prepared WAV and the JSON whisper writes beside it are removed by [`PreparedWav`] on
//! every path out of [`Transcriber::transcribe_file`], including a cancel and an error.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use slate_audio::{AudioBuffer, AudioError, ScanOptions};
use thiserror::Error;

use crate::whisper::{self, TranscribeError, Transcript, WhisperConfig};

/// How often a running whisper child is checked for cancellation.
///
/// Ten milliseconds is short enough that a cancel feels immediate and long enough that the
/// poll costs nothing against a transcription that takes seconds.
pub const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Counter that keeps two prepared files in one process from colliding.
static PREPARED_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A handle another thread uses to stop a run.
///
/// The token is cloned into whichever thread owns the cancel button; the pipeline reads the
/// same flag, so no lock and no channel is needed to stop a batch.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// A token that has not been cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the run to stop. Calling this twice is harmless.
    // The desktop shell cancels through this handle in T015; the CLI has no cancel control
    // yet, so only the tests call it today.
    #[allow(dead_code)]
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether a cancel has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// One step of a run, reported as it happens.
///
/// `index` is one-based and `total` is the number of files the scan found, so a caller can
/// render "3 of 12" without keeping its own counter.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// A file is about to be decoded.
    Started {
        /// One-based position in the batch.
        index: usize,
        /// The number of files in the batch.
        total: usize,
        /// The file being transcribed.
        path: PathBuf,
    },
    /// The file decoded and resampled; whisper is about to run.
    Prepared {
        /// One-based position in the batch.
        index: usize,
        /// The number of files in the batch.
        total: usize,
        /// The file being transcribed.
        path: PathBuf,
        /// Frames in the prepared 16 kHz mono buffer.
        frames: usize,
        /// Duration of the prepared buffer in seconds.
        duration_seconds: f64,
    },
    /// The file produced a transcript.
    Transcribed {
        /// One-based position in the batch.
        index: usize,
        /// The number of files in the batch.
        total: usize,
        /// The file that was transcribed.
        path: PathBuf,
        /// The transcript, with word timings.
        transcript: Transcript,
    },
    /// The file failed; the batch continues with the next one.
    Failed {
        /// One-based position in the batch.
        index: usize,
        /// The number of files in the batch.
        total: usize,
        /// The file that failed.
        path: PathBuf,
        /// The message the review UI shows next to the row.
        message: String,
    },
    /// The run stopped because the token was cancelled.
    Cancelled {
        /// One-based position in the batch.
        index: usize,
        /// The number of files in the batch.
        total: usize,
        /// The file that was interrupted, or the next one when the cancel landed between
        /// files.
        path: PathBuf,
    },
}

/// What happened to one file in a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileResult {
    /// The file produced a transcript.
    Transcribed(Transcript),
    /// The file failed, with the message the review UI shows.
    Failed(String),
    /// The file was interrupted by a cancel.
    Cancelled,
}

/// One file's outcome, paired with its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOutcome {
    /// The file the outcome belongs to.
    pub path: PathBuf,
    /// What happened to it.
    pub result: FileResult,
}

/// The outcome of a whole batch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchOutcome {
    files: Vec<FileOutcome>,
    cancelled: bool,
}

impl BatchOutcome {
    /// The per-file outcomes, in scan order.
    #[must_use]
    pub fn files(&self) -> &[FileOutcome] {
        &self.files
    }

    /// Whether the run stopped on a cancel.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    /// The number of files that produced a transcript.
    #[must_use]
    pub fn succeeded(&self) -> usize {
        self.files
            .iter()
            .filter(|file| matches!(file.result, FileResult::Transcribed(_)))
            .count()
    }

    /// The number of files that failed.
    #[must_use]
    pub fn failed(&self) -> usize {
        self.files
            .iter()
            .filter(|file| matches!(file.result, FileResult::Failed(_)))
            .count()
    }

    /// The number of files the batch reached.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether the batch reached no files at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Whether any file failed or the run was cancelled.
    #[must_use]
    pub fn has_failures(&self) -> bool {
        self.cancelled || self.failed() > 0
    }
}

/// Why a transcription run stopped.
#[derive(Debug, Error)]
pub enum PipelineError {
    /// The file could not be decoded or resampled.
    #[error("{0}")]
    Audio(#[from] AudioError),

    /// Whisper could not run or its output could not be read.
    #[error("{0}")]
    Transcribe(#[from] TranscribeError),

    /// The run was cancelled before it finished.
    #[error("transcription cancelled")]
    Cancelled,
}

/// A temporary 16 kHz mono WAV and the JSON whisper writes beside it.
///
/// Whisper reads a path, not a buffer, so the prepared audio has to touch the disk. The
/// guard removes both files when it is dropped, so a cancel or a failed transcription cannot
/// leave a stray file in the scratch directory.
#[derive(Debug)]
pub struct PreparedWav {
    path: PathBuf,
}

impl PreparedWav {
    /// Write `buffer` to a uniquely named file in `directory`.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Io`] when the file cannot be written.
    pub fn create_in(directory: &Path, buffer: &AudioBuffer) -> Result<Self, AudioError> {
        let unique = PREPARED_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!("slate-{}-{unique}.wav", std::process::id()));
        slate_audio::write_pcm16(&path, buffer)?;
        Ok(Self { path })
    }

    /// The path Whisper should read.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PreparedWav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(whisper::output_paths(&self.path).json);
    }
}

/// Runs the pipeline over one file or a whole folder.
#[derive(Debug)]
pub struct Transcriber {
    config: WhisperConfig,
    cancel: CancelToken,
    scratch: PathBuf,
}

impl Transcriber {
    /// A transcriber that reads its configuration from `config`.
    ///
    /// `cancel` is the token another thread cancels, and `scratch` is the directory the
    /// prepared WAV is written to before whisper reads it.
    #[must_use]
    pub fn new(config: WhisperConfig, cancel: CancelToken, scratch: impl Into<PathBuf>) -> Self {
        Self {
            config,
            cancel,
            scratch: scratch.into(),
        }
    }

    /// The whisper model this transcriber runs, which the scan cache keys on.
    #[must_use]
    pub fn model(&self) -> &Path {
        &self.config.model
    }

    /// Transcribe one file.
    ///
    /// # Errors
    ///
    /// Returns [`PipelineError::Cancelled`] when the token was cancelled before the file
    /// started or while whisper was running, [`PipelineError::Audio`] when the file cannot be
    /// decoded or resampled, and [`PipelineError::Transcribe`] when whisper cannot run or its
    /// output cannot be read.
    pub fn transcribe_file(&self, path: &Path) -> Result<Transcript, PipelineError> {
        self.transcribe_file_reporting(path, &mut |_| {})
    }

    /// Transcribe one file, calling `on_prepared` once the audio is ready for whisper.
    ///
    /// # Errors
    ///
    /// As [`Transcriber::transcribe_file`].
    pub fn transcribe_file_reporting(
        &self,
        path: &Path,
        on_prepared: &mut dyn FnMut(&AudioBuffer),
    ) -> Result<Transcript, PipelineError> {
        if self.cancel.is_cancelled() {
            return Err(PipelineError::Cancelled);
        }
        let file = slate_audio::decode_path(path)?;
        let prepared_audio = file.audio.to_transcription_input()?;
        let prepared = PreparedWav::create_in(&self.scratch, &prepared_audio)?;
        on_prepared(&prepared_audio);
        self.run_whisper(prepared.path())
    }

    /// Transcribe every audio file under `root`, reporting each step to `progress`.
    ///
    /// A file that fails is recorded and the batch continues; only a scan failure or a
    /// cancel stops the run.
    ///
    /// # Errors
    ///
    /// Returns [`PipelineError::Audio`] when `root` is not a readable directory.
    pub fn run_batch(
        &self,
        root: &Path,
        options: &ScanOptions,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<BatchOutcome, PipelineError> {
        let report = slate_audio::scan(root, options)?;
        let total = report.len();
        let mut files = Vec::with_capacity(total);
        let mut cancelled = false;

        for (offset, path) in report.files().iter().enumerate() {
            let index = offset + 1;
            if self.cancel.is_cancelled() {
                progress(Progress::Cancelled {
                    index,
                    total,
                    path: path.clone(),
                });
                cancelled = true;
                break;
            }
            progress(Progress::Started {
                index,
                total,
                path: path.clone(),
            });

            let outcome = {
                let mut on_prepared = |buffer: &AudioBuffer| {
                    progress(Progress::Prepared {
                        index,
                        total,
                        path: path.clone(),
                        frames: buffer.frames(),
                        duration_seconds: buffer.duration_seconds(),
                    });
                };
                self.transcribe_file_reporting(path, &mut on_prepared)
            };

            match outcome {
                Ok(transcript) => {
                    progress(Progress::Transcribed {
                        index,
                        total,
                        path: path.clone(),
                        transcript: transcript.clone(),
                    });
                    files.push(FileOutcome {
                        path: path.clone(),
                        result: FileResult::Transcribed(transcript),
                    });
                }
                Err(PipelineError::Cancelled) => {
                    progress(Progress::Cancelled {
                        index,
                        total,
                        path: path.clone(),
                    });
                    files.push(FileOutcome {
                        path: path.clone(),
                        result: FileResult::Cancelled,
                    });
                    cancelled = true;
                    break;
                }
                Err(error) => {
                    let message = error.to_string();
                    progress(Progress::Failed {
                        index,
                        total,
                        path: path.clone(),
                        message: message.clone(),
                    });
                    files.push(FileOutcome {
                        path: path.clone(),
                        result: FileResult::Failed(message),
                    });
                }
            }
        }

        Ok(BatchOutcome { files, cancelled })
    }

    /// Spawn whisper, wait for it, and read the JSON it wrote.
    fn run_whisper(&self, wav: &Path) -> Result<Transcript, PipelineError> {
        let paths = whisper::output_paths(wav);
        let arguments = self.config.arguments(wav, &paths.base);
        let mut child =
            slate_audio::Cancellable::spawn(&self.config.binary, &arguments).map_err(|source| {
                TranscribeError::NotInstalled {
                    binary: self.config.binary.display().to_string(),
                    source,
                }
            })?;

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(source) => return Err(TranscribeError::Wait { source }.into()),
            }
            if self.cancel.is_cancelled() {
                let _ = child.cancel();
                return Err(PipelineError::Cancelled);
            }
            std::thread::sleep(CANCEL_POLL_INTERVAL);
        };

        if !status.success() {
            return Err(TranscribeError::ExitStatus(status.to_string()).into());
        }
        Ok(whisper::read_output(&paths.json)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer() -> AudioBuffer {
        AudioBuffer::new(16_000, 1, vec![0.1; 160]).expect("buffer")
    }

    #[test]
    fn a_new_token_is_not_cancelled() {
        let token = CancelToken::new();

        assert!(!token.is_cancelled());
    }

    #[test]
    fn a_cancelled_token_stays_cancelled_across_clones() {
        let token = CancelToken::new();
        let clone = token.clone();

        clone.cancel();

        assert!(token.is_cancelled());
        assert!(clone.is_cancelled());
    }

    #[test]
    fn cancelling_twice_is_harmless() {
        let token = CancelToken::new();

        token.cancel();
        token.cancel();

        assert!(token.is_cancelled());
    }

    #[test]
    fn a_prepared_file_is_written_and_then_removed() {
        let dir = tempfile::tempdir().expect("temp dir");

        let path = {
            let prepared = PreparedWav::create_in(dir.path(), &buffer()).expect("prepared");
            let path = prepared.path().to_path_buf();
            assert!(path.is_file(), "{} should exist", path.display());
            let decoded = slate_audio::decode_file(&path).expect("decoded");
            assert_eq!(decoded.audio.frames(), 160);
            path
        };

        assert!(!path.exists(), "{} should be removed", path.display());
    }

    #[test]
    fn dropping_a_prepared_file_removes_the_whisper_json_too() {
        let dir = tempfile::tempdir().expect("temp dir");

        {
            let prepared = PreparedWav::create_in(dir.path(), &buffer()).expect("prepared");
            std::fs::write(whisper::output_paths(prepared.path()).json, b"{}").expect("json");
        }

        assert_eq!(
            std::fs::read_dir(dir.path()).expect("read dir").count(),
            0,
            "the scratch directory must be empty after a drop"
        );
    }

    #[test]
    fn two_prepared_files_get_different_names() {
        let dir = tempfile::tempdir().expect("temp dir");

        let first = PreparedWav::create_in(dir.path(), &buffer()).expect("first");
        let second = PreparedWav::create_in(dir.path(), &buffer()).expect("second");

        assert_ne!(first.path(), second.path());
    }

    #[test]
    fn a_prepared_file_in_a_missing_directory_is_an_io_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let missing = dir.path().join("absent");

        let error = PreparedWav::create_in(&missing, &buffer()).expect_err("missing directory");

        assert!(matches!(error, AudioError::Io { .. }));
    }

    #[test]
    fn a_batch_outcome_counts_its_results() {
        let outcome = BatchOutcome {
            files: vec![
                FileOutcome {
                    path: PathBuf::from("a.wav"),
                    result: FileResult::Transcribed(Transcript::default()),
                },
                FileOutcome {
                    path: PathBuf::from("b.wav"),
                    result: FileResult::Failed("bad".into()),
                },
                FileOutcome {
                    path: PathBuf::from("c.wav"),
                    result: FileResult::Cancelled,
                },
            ],
            cancelled: true,
        };

        assert_eq!(outcome.len(), 3);
        assert!(!outcome.is_empty());
        assert_eq!(outcome.succeeded(), 1);
        assert_eq!(outcome.failed(), 1);
        assert!(outcome.is_cancelled());
        assert!(outcome.has_failures());
    }

    #[test]
    fn an_empty_batch_outcome_has_no_failures() {
        let outcome = BatchOutcome::default();

        assert!(outcome.is_empty());
        assert_eq!(outcome.len(), 0);
        assert_eq!(outcome.succeeded(), 0);
        assert_eq!(outcome.failed(), 0);
        assert!(!outcome.has_failures());
    }

    #[test]
    fn a_batch_with_only_successes_has_no_failures() {
        let outcome = BatchOutcome {
            files: vec![FileOutcome {
                path: PathBuf::from("a.wav"),
                result: FileResult::Transcribed(Transcript::default()),
            }],
            cancelled: false,
        };

        assert!(!outcome.has_failures());
    }

    #[test]
    fn a_cancelled_run_is_reported_without_a_failure() {
        let error = PipelineError::Cancelled;

        assert_eq!(error.to_string(), "transcription cancelled");
    }

    #[test]
    fn an_audio_failure_is_reported_through_the_pipeline() {
        let error = PipelineError::from(AudioError::NoChannels);

        assert_eq!(error.to_string(), "channel count is zero");
    }

    #[test]
    fn a_transcribe_failure_is_reported_through_the_pipeline() {
        let error = PipelineError::from(TranscribeError::Json("bad".into()));

        assert_eq!(
            error.to_string(),
            "transcript is not valid whisper JSON: bad"
        );
    }

    #[cfg(unix)]
    fn config(binary: &Path) -> WhisperConfig {
        WhisperConfig {
            binary: binary.to_path_buf(),
            model: PathBuf::from("models/ggml-base.en.bin"),
        }
    }

    fn missing_binary() -> WhisperConfig {
        WhisperConfig {
            binary: PathBuf::from("definitely-not-a-real-binary-xyz"),
            model: PathBuf::from("models/ggml-base.en.bin"),
        }
    }

    fn write_wav(path: &Path, frames: usize) {
        let buffer = AudioBuffer::new(16_000, 1, vec![0.0; frames]).expect("buffer");
        std::fs::write(path, slate_audio::encode_pcm16(&buffer)).expect("wav");
    }

    /// Write an executable POSIX shell script that stands in for whisper.
    ///
    /// The real binary is never installed for a test, and a script keeps the pipeline's
    /// spawn, wait and cancel paths exercised without a model on disk. The bytes are written
    /// by a child `sh`, not by this process: a write descriptor held here would be inherited
    /// by any fork another test thread makes, and `execve` then fails with `ETXTBSY` on the
    /// script it is about to run.
    #[cfg(unix)]
    fn fake_whisper(directory: &Path, body: &str) -> PathBuf {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};

        let path = directory.join("fake-whisper.sh");
        let mut child = Command::new("sh")
            .args(["-c", "cat > \"$1\"", "sh"])
            .arg(&path)
            .stdin(Stdio::piped())
            .spawn()
            .expect("spawn sh");
        child
            .stdin
            .as_mut()
            .expect("stdin")
            .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
            .expect("write script");
        assert!(child.wait().expect("wait").success(), "sh could not write");
        let mut permissions = std::fs::metadata(&path).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("chmod");
        path
    }

    /// The shell fragment that finds the `-of` base whisper was told to write to.
    #[cfg(unix)]
    const OUTPUT_BASE: &str = "base=''\n\
         prev=''\n\
         for argument in \"$@\"; do\n\
           if [ \"$prev\" = '-of' ]; then base=\"$argument\"; fi\n\
           prev=\"$argument\"\n\
         done\n";

    /// The shell fragment that writes a fixed transcript where whisper was told to.
    #[cfg(unix)]
    const WRITE_TRANSCRIPT: &str = "printf '%s' '{\"transcription\":[{\"offsets\":{\"from\":0,\"to\":900},\"text\":\" door creak\",\"tokens\":[{\"offsets\":{\"from\":0,\"to\":400},\"text\":\" door\"},{\"offsets\":{\"from\":400,\"to\":900},\"text\":\" creak\"}]}]}' > \"$base.json\"";

    #[cfg(unix)]
    fn process_is_alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[cfg(unix)]
    fn wait_for(path: &Path) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !path.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "{} never appeared",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_cancelled_token_stops_a_file_before_it_is_decoded() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cancel = CancelToken::new();
        cancel.cancel();
        let transcriber = Transcriber::new(missing_binary(), cancel, dir.path());

        let error = transcriber
            .transcribe_file(&dir.path().join("absent.wav"))
            .expect_err("cancelled");

        assert!(matches!(error, PipelineError::Cancelled));
    }

    #[test]
    fn a_batch_over_a_missing_directory_is_an_audio_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let transcriber = Transcriber::new(missing_binary(), CancelToken::new(), dir.path());

        let error = transcriber
            .run_batch(
                &dir.path().join("absent"),
                &ScanOptions::default(),
                &mut |_| {},
            )
            .expect_err("missing directory");

        assert!(matches!(
            error,
            PipelineError::Audio(AudioError::NotADirectory { .. })
        ));
    }

    #[test]
    fn a_cancelled_token_stops_a_batch_before_the_first_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_wav(&dir.path().join("take.wav"), 1_600);
        let cancel = CancelToken::new();
        cancel.cancel();
        let transcriber = Transcriber::new(missing_binary(), cancel, dir.path());
        let mut events = Vec::new();

        let outcome = transcriber
            .run_batch(dir.path(), &ScanOptions::default(), &mut |event| {
                events.push(event);
            })
            .expect("batch");

        assert!(outcome.is_cancelled());
        assert!(outcome.is_empty());
        assert!(matches!(
            events.as_slice(),
            [Progress::Cancelled {
                index: 1,
                total: 1,
                ..
            }]
        ));
    }

    #[test]
    fn a_missing_whisper_binary_is_reported_per_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("take.wav"), 1_600);
        let transcriber = Transcriber::new(missing_binary(), CancelToken::new(), scratch.path());
        let mut events = Vec::new();

        let outcome = transcriber
            .run_batch(dir.path(), &ScanOptions::default(), &mut |event| {
                events.push(event);
            })
            .expect("batch");

        assert_eq!(outcome.failed(), 1);
        assert!(matches!(
            events.as_slice(),
            [
                Progress::Started {
                    index: 1,
                    total: 1,
                    ..
                },
                Progress::Prepared { frames: 1_600, .. },
                Progress::Failed { index: 1, .. }
            ]
        ));
        assert_eq!(
            std::fs::read_dir(scratch.path()).expect("read dir").count(),
            0,
            "a failed file must leave no temporary file behind"
        );
    }

    #[cfg(unix)]
    #[test]
    fn progress_reports_every_stage_for_each_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let binary = fake_whisper(dir.path(), &format!("{OUTPUT_BASE}{WRITE_TRANSCRIPT}"));
        write_wav(&dir.path().join("a.wav"), 1_600);
        write_wav(&dir.path().join("b.wav"), 3_200);
        let transcriber = Transcriber::new(config(&binary), CancelToken::new(), scratch.path());
        let mut events = Vec::new();

        let outcome = transcriber
            .run_batch(dir.path(), &ScanOptions::default(), &mut |event| {
                events.push(event);
            })
            .expect("batch");

        assert_eq!(outcome.succeeded(), 2);
        assert!(!outcome.has_failures());
        let stages: Vec<(&str, usize)> = events
            .iter()
            .map(|event| match event {
                Progress::Started { index, .. } => ("started", *index),
                Progress::Prepared { index, .. } => ("prepared", *index),
                Progress::Transcribed { index, .. } => ("transcribed", *index),
                Progress::Failed { index, .. } => ("failed", *index),
                Progress::Cancelled { index, .. } => ("cancelled", *index),
            })
            .collect();
        assert_eq!(
            stages,
            vec![
                ("started", 1),
                ("prepared", 1),
                ("transcribed", 1),
                ("started", 2),
                ("prepared", 2),
                ("transcribed", 2),
            ]
        );
        let first = outcome.files().first().expect("first file");
        match &first.result {
            FileResult::Transcribed(transcript) => {
                assert_eq!(transcript.text(), "door creak");
                assert_eq!(transcript.word_count(), 2);
            }
            other => panic!("expected a transcript, got {other:?}"),
        }
        assert_eq!(
            std::fs::read_dir(scratch.path()).expect("read dir").count(),
            0,
            "a finished batch must leave no temporary file behind"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_cancel_kills_and_reaps_the_whisper_child() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let pid_file = dir.path().join("child.pid");
        let binary = fake_whisper(
            dir.path(),
            &format!(
                "printf '%s' \"$$\" > '{}'\nexec sleep 30",
                pid_file.display()
            ),
        );
        write_wav(&dir.path().join("take.wav"), 1_600);
        let cancel = CancelToken::new();
        let transcriber = Transcriber::new(config(&binary), cancel.clone(), scratch.path());

        let result = std::thread::scope(|scope| {
            let handle = scope.spawn(|| transcriber.transcribe_file(&dir.path().join("take.wav")));
            wait_for(&pid_file);
            let pid: u32 = std::fs::read_to_string(&pid_file)
                .expect("pid")
                .trim()
                .parse()
                .expect("pid number");
            assert!(
                process_is_alive(pid),
                "the child must be running before the cancel"
            );
            cancel.cancel();
            let result = handle.join().expect("joined");
            (result, pid)
        });

        let (result, pid) = result;
        assert!(
            matches!(result, Err(PipelineError::Cancelled)),
            "got {result:?}"
        );
        assert!(
            !process_is_alive(pid),
            "the whisper child {pid} must be killed and reaped, not orphaned"
        );
        assert_eq!(
            std::fs::read_dir(scratch.path()).expect("read dir").count(),
            0,
            "a cancel must leave no temporary file behind"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_non_zero_exit_is_reported_as_a_failure() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let binary = fake_whisper(dir.path(), "exit 3");
        write_wav(&dir.path().join("take.wav"), 1_600);
        let transcriber = Transcriber::new(config(&binary), CancelToken::new(), scratch.path());

        let error = transcriber
            .transcribe_file(&dir.path().join("take.wav"))
            .expect_err("failed");

        assert!(
            matches!(
                error,
                PipelineError::Transcribe(TranscribeError::ExitStatus(_))
            ),
            "got {error:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_run_that_writes_no_json_is_reported_as_a_failure() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let binary = fake_whisper(dir.path(), "exit 0");
        write_wav(&dir.path().join("take.wav"), 1_600);
        let transcriber = Transcriber::new(config(&binary), CancelToken::new(), scratch.path());

        let error = transcriber
            .transcribe_file(&dir.path().join("take.wav"))
            .expect_err("no output");

        assert!(
            matches!(
                error,
                PipelineError::Transcribe(TranscribeError::MissingOutput(_))
            ),
            "got {error:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_file_does_not_stop_the_batch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let binary = fake_whisper(dir.path(), &format!("{OUTPUT_BASE}{WRITE_TRANSCRIPT}"));
        std::fs::write(dir.path().join("a.wav"), b"RIFF\xff\xff\xff\xffWAVEfmt ").expect("junk");
        write_wav(&dir.path().join("b.wav"), 1_600);
        let transcriber = Transcriber::new(config(&binary), CancelToken::new(), scratch.path());

        let outcome = transcriber
            .run_batch(dir.path(), &ScanOptions::default(), &mut |_| {})
            .expect("batch");

        assert_eq!(outcome.len(), 2);
        assert_eq!(outcome.failed(), 1);
        assert_eq!(outcome.succeeded(), 1);
        assert!(outcome.has_failures());
        assert!(!outcome.is_cancelled());
    }
}
