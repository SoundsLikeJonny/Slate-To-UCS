//! The scan plan: walk a folder, transcribe each file, predict, and record one row each.
//!
//! [`run_scan`] is everything `slate scan` does below the command line: it walks the folder
//! with [`slate_audio::scan`], transcribes each file through the [`Transcriber`] pipeline,
//! sends the transcripts to the engine in batches of [`PREDICT_BATCH`], and returns one
//! [`ScanRow`] per file. A file that fails to decode or transcribe becomes a row carrying an
//! error rather than stopping the run, because one bad take in a 200-file session must not
//! lose the other 199.
//!
//! The same [`ScanState`] document is both the plan and the resume record. `--resume` reads
//! it back and skips every file whose [`CacheKey`] — path, modification time, size and the
//! whisper model — already appears in it, so a cancelled run continues where it stopped and
//! an unchanged file is never transcribed or predicted twice. The document carries
//! [`STATE_VERSION`], and a version this build does not write is refused rather than guessed
//! at.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slate_audio::{AudioBuffer, AudioError, ScanOptions};
use slate_engine::{Engine, EngineError, Prediction};
use slate_ucs::UcsFilename;
use thiserror::Error;

use crate::pipeline::{PipelineError, Progress, Transcriber};
use crate::whisper::TranscribeError;

/// The version of the plan document and of the resume state file.
///
/// Version 2 added the whisper model to the document and to every cache key, so a version 1
/// document is refused instead of being resumed against a model it was not written with.
pub const STATE_VERSION: u32 = 2;

/// How many transcripts go into one `/predict` request.
///
/// The engine caps a request at 512 texts, and a batch of 32 keeps one slow prediction from
/// holding up a whole folder while still amortising the round trip.
pub const PREDICT_BATCH: usize = 32;

/// One row of the plan: one file and what the pipeline decided for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanRow {
    /// The file, as the walk found it.
    pub path: String,
    /// Modification time in milliseconds since the Unix epoch.
    pub modified_ms: u64,
    /// Size in bytes.
    pub size: u64,
    /// The transcript the classifier saw.
    pub transcript: String,
    /// The chosen CatID, empty when the file failed.
    pub cat_id: String,
    /// `confident`, `category_fallback` or `unknown`, empty when the file failed.
    pub decision: String,
    /// Calibrated CatID confidence.
    pub confidence: f64,
    /// The planned UCS filename, including the source file's extension.
    pub filename: String,
    /// Suggested keywords.
    pub keywords: Vec<String>,
    /// Why the file failed, when it did.
    pub error: Option<String>,
}

impl ScanRow {
    /// Whether this row records a failure rather than a prediction.
    #[must_use]
    pub fn is_failed(&self) -> bool {
        self.error.is_some()
    }

    /// The cache key this row is stored under for `model`.
    #[must_use]
    pub fn cache_key(&self, model: &str) -> CacheKey {
        CacheKey {
            path: self.path.clone(),
            modified_ms: self.modified_ms,
            size: self.size,
            model: model.to_string(),
        }
    }
}

/// The key a cached row is stored under: the file's path, modification time and size, and the
/// whisper model that produced its transcript.
///
/// Every part is in the key on purpose. A file edited in place keeps its path, a rewrite
/// usually changes the size, and a different model produces a different transcript from the
/// same audio, so a change to any one of them must re-run the file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    /// The file, as the walk found it.
    pub path: String,
    /// Modification time in milliseconds since the Unix epoch.
    pub modified_ms: u64,
    /// Size in bytes.
    pub size: u64,
    /// The whisper model that produced the transcript.
    pub model: String,
}

/// The plan document, and the resume state file, which share one shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanState {
    /// The version of this document.
    pub state_version: u32,
    /// The whisper model every row was produced with, which is part of every cache key.
    ///
    /// A document written before this field existed deserialises with an empty model and is
    /// then refused by the version gate, so serde never reports the mismatch instead.
    #[serde(default)]
    pub model: String,
    /// The rows, in scan order.
    pub rows: Vec<ScanRow>,
}

impl ScanState {
    /// A document at the current [`STATE_VERSION`].
    #[must_use]
    pub fn new(model: impl Into<String>, rows: Vec<ScanRow>) -> Self {
        Self {
            state_version: STATE_VERSION,
            model: model.into(),
            rows,
        }
    }

    /// The cache keys this document records, one per row.
    #[must_use]
    pub fn cache_keys(&self) -> HashSet<CacheKey> {
        self.rows
            .iter()
            .map(|row| row.cache_key(&self.model))
            .collect()
    }
}

/// What one scan run should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanRequest {
    /// The folder to walk.
    pub directory: PathBuf,
    /// Creator ID block for the planned filename.
    pub creator: Option<String>,
    /// Source ID block for the planned filename.
    pub source: Option<String>,
    /// Stop after this many files, once resumed files are skipped.
    pub limit: Option<usize>,
    /// Skip files the state file already records.
    pub resume: bool,
    /// The state file to read when resuming and to write afterwards.
    pub state: Option<PathBuf>,
}

/// The result of a scan run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScanOutcome {
    model: String,
    rows: Vec<ScanRow>,
    skipped: usize,
    scanned: usize,
}

impl ScanOutcome {
    /// The whisper model the rows were produced with.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Every row, resumed rows first and then the files this run reached.
    #[must_use]
    pub fn rows(&self) -> &[ScanRow] {
        &self.rows
    }

    /// How many files the walk found.
    #[must_use]
    pub fn scanned(&self) -> usize {
        self.scanned
    }

    /// How many files the state file already recorded.
    #[must_use]
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    /// How many rows record a failure.
    #[must_use]
    pub fn failed(&self) -> usize {
        self.rows.iter().filter(|row| row.is_failed()).count()
    }

    /// Whether any file failed.
    #[must_use]
    pub fn has_failures(&self) -> bool {
        self.failed() > 0
    }
}

/// A file's modification time and size, which together are the resume key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    /// Modification time in milliseconds since the Unix epoch.
    pub modified_ms: u64,
    /// Size in bytes.
    pub size: u64,
}

/// Everything that can stop a scan run.
#[derive(Debug, Error)]
pub enum ScanError {
    /// The folder could not be walked.
    #[error("{0}")]
    Audio(#[from] AudioError),

    /// The engine could not be reached or refused the batch.
    #[error("{0}")]
    Engine(#[from] EngineError),

    /// Whisper is not installed, so no file in the run could be transcribed.
    #[error("{0}")]
    Whisper(#[from] TranscribeError),

    /// The engine answered a batch with a different number of predictions than texts.
    #[error("the engine returned {found} predictions for {expected} texts")]
    PredictionCount {
        /// The number of texts sent.
        expected: usize,
        /// The number of predictions returned.
        found: usize,
    },

    /// The resume state file could not be read, or is not a version this build understands.
    #[error("state file {path}: {reason}")]
    State {
        /// The state file involved.
        path: String,
        /// What went wrong.
        reason: String,
    },

    /// A file's metadata could not be read.
    #[error("{path}: {reason}")]
    Metadata {
        /// The file involved.
        path: String,
        /// What went wrong.
        reason: String,
    },

    /// The plan could not be rendered or written.
    #[error("{path}: {reason}")]
    Output {
        /// The file or stream involved.
        path: String,
        /// What went wrong.
        reason: String,
    },

    /// The request is not valid.
    #[error("{0}")]
    User(String),
}

/// The one engine call a scan needs, so a test can answer without a server.
pub trait Predictor {
    /// Predict one batch of transcripts, in the order they were sent.
    ///
    /// # Errors
    ///
    /// Returns the engine's error unchanged.
    fn predict(&self, texts: &[String]) -> Result<Vec<Prediction>, EngineError>;
}

impl Predictor for Engine {
    fn predict(&self, texts: &[String]) -> Result<Vec<Prediction>, EngineError> {
        Engine::predict(self, texts, None)
    }
}

/// Walk `request.directory`, transcribe and predict every file, and return the plan.
///
/// A file that fails to decode or transcribe becomes a failed row and the run continues. A
/// missing whisper binary stops the run, because every remaining file would fail the same
/// way. A resumed file is skipped only when its [`CacheKey`] matches a row in the state file,
/// so a changed file or a changed model is transcribed and predicted again, and its new row
/// replaces the old one rather than being added beside it.
///
/// # Errors
///
/// Returns [`ScanError::Audio`] when the folder cannot be walked, [`ScanError::State`] when
/// the resume state file cannot be read or is a version this build does not write,
/// [`ScanError::Metadata`] when a file's metadata cannot be read, [`ScanError::Whisper`] when
/// whisper is not installed, and [`ScanError::Engine`] or [`ScanError::PredictionCount`] when
/// the engine fails or answers a batch with the wrong number of predictions.
pub fn run_scan(
    request: &ScanRequest,
    transcriber: &Transcriber,
    predictor: &dyn Predictor,
    progress: &mut dyn FnMut(Progress),
) -> Result<ScanOutcome, ScanError> {
    let report = slate_audio::scan(&request.directory, &ScanOptions::default())?;
    let model = transcriber.model().display().to_string();
    let (previous, resumed) = match (&request.state, request.resume) {
        (Some(path), true) => match read_state(path)? {
            Some(state) => {
                let keys = state.cache_keys();
                (state.rows, keys)
            }
            None => (Vec::new(), HashSet::new()),
        },
        _ => (Vec::new(), HashSet::new()),
    };

    let mut skipped = 0;
    let mut candidates: Vec<(PathBuf, FileStamp)> = Vec::new();
    for path in report.files() {
        let stamp = file_stamp(path)?;
        let key = CacheKey {
            path: path.display().to_string(),
            modified_ms: stamp.modified_ms,
            size: stamp.size,
            model: model.clone(),
        };
        if resumed.contains(&key) {
            skipped += 1;
        } else {
            candidates.push((path.clone(), stamp));
        }
    }
    if let Some(limit) = request.limit {
        candidates.truncate(limit);
    }

    let total = candidates.len();
    let rerun: HashSet<String> = candidates
        .iter()
        .map(|(path, _)| path.display().to_string())
        .collect();
    let mut rows: Vec<ScanRow> = previous
        .into_iter()
        .filter(|row| !rerun.contains(&row.path))
        .collect();
    let mut transcribed: Vec<(usize, String)> = Vec::new();
    for (offset, (path, stamp)) in candidates.iter().enumerate() {
        let index = offset + 1;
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
            transcriber.transcribe_file_reporting(path, &mut on_prepared)
        };

        match outcome {
            Ok(transcript) => {
                progress(Progress::Transcribed {
                    index,
                    total,
                    path: path.clone(),
                    transcript: transcript.clone(),
                });
                let text = transcript.text();
                rows.push(ScanRow {
                    path: path.display().to_string(),
                    modified_ms: stamp.modified_ms,
                    size: stamp.size,
                    transcript: text.clone(),
                    cat_id: String::new(),
                    decision: String::new(),
                    confidence: 0.0,
                    filename: String::new(),
                    keywords: Vec::new(),
                    error: None,
                });
                transcribed.push((rows.len() - 1, text));
            }
            Err(PipelineError::Transcribe(error @ TranscribeError::NotInstalled { .. })) => {
                return Err(ScanError::Whisper(error));
            }
            Err(error) => {
                let message = error.to_string();
                progress(Progress::Failed {
                    index,
                    total,
                    path: path.clone(),
                    message: message.clone(),
                });
                rows.push(ScanRow {
                    path: path.display().to_string(),
                    modified_ms: stamp.modified_ms,
                    size: stamp.size,
                    transcript: String::new(),
                    cat_id: String::new(),
                    decision: String::new(),
                    confidence: 0.0,
                    filename: String::new(),
                    keywords: Vec::new(),
                    error: Some(message),
                });
            }
        }
    }

    for chunk in transcribed.chunks(PREDICT_BATCH) {
        let texts: Vec<String> = chunk.iter().map(|(_, text)| text.clone()).collect();
        let predictions = predictor.predict(&texts)?;
        if predictions.len() != texts.len() {
            return Err(ScanError::PredictionCount {
                expected: texts.len(),
                found: predictions.len(),
            });
        }
        for ((row_index, _), prediction) in chunk.iter().zip(predictions) {
            let row = &mut rows[*row_index];
            row.cat_id = prediction.cat_id.clone();
            row.decision = prediction.decision.clone();
            row.confidence = prediction.confidence;
            row.keywords = prediction.keywords.clone();
            row.filename = plan_filename(
                &prediction,
                request.creator.as_deref(),
                request.source.as_deref(),
                extension_of(&row.path).as_deref(),
            );
        }
    }

    Ok(ScanOutcome {
        model,
        rows,
        skipped,
        scanned: report.len(),
    })
}

/// The state file that belongs to an output file: `plan.csv` becomes `plan.state.json`.
#[must_use]
pub fn state_path(output: &Path) -> PathBuf {
    output.with_extension("state.json")
}

/// Read a resume state file, or `None` when it does not exist yet.
///
/// # Errors
///
/// Returns [`ScanError::State`] when the file cannot be read, is not a [`ScanState`]
/// document, or carries a `state_version` other than [`STATE_VERSION`].
pub fn read_state(path: &Path) -> Result<Option<ScanState>, ScanError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ScanError::State {
                path: path.display().to_string(),
                reason: error.to_string(),
            })
        }
    };
    let state: ScanState = serde_json::from_str(&text).map_err(|error| ScanError::State {
        path: path.display().to_string(),
        reason: error.to_string(),
    })?;
    if state.state_version != STATE_VERSION {
        return Err(ScanError::State {
            path: path.display().to_string(),
            reason: format!(
                "state_version {} is not supported, this build writes {STATE_VERSION}",
                state.state_version
            ),
        });
    }
    Ok(Some(state))
}

/// Write a resume state file.
///
/// # Errors
///
/// Returns [`ScanError::State`] when the document cannot be serialised or the file cannot be
/// written.
pub fn write_state(path: &Path, state: &ScanState) -> Result<(), ScanError> {
    let text = serde_json::to_string_pretty(state).map_err(|error| ScanError::State {
        path: path.display().to_string(),
        reason: error.to_string(),
    })?;
    std::fs::write(path, text).map_err(|error| ScanError::State {
        path: path.display().to_string(),
        reason: error.to_string(),
    })
}

/// Remove the persisted state for a folder, returning whether a file was removed.
///
/// A folder that never had a state file is not an error, so clearing twice is harmless.
///
/// # Errors
///
/// Returns [`ScanError::State`] when the file exists but cannot be removed.
pub fn clear_state(path: &Path) -> Result<bool, ScanError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(ScanError::State {
            path: path.display().to_string(),
            reason: error.to_string(),
        }),
    }
}

/// Read a file's modification time and size.
///
/// # Errors
///
/// Returns [`ScanError::Metadata`] when the file cannot be stat'd, or when its modification
/// time is before the Unix epoch.
pub fn file_stamp(path: &Path) -> Result<FileStamp, ScanError> {
    let metadata = std::fs::metadata(path).map_err(|error| ScanError::Metadata {
        path: path.display().to_string(),
        reason: error.to_string(),
    })?;
    let modified = metadata
        .modified()
        .map_err(|error| ScanError::Metadata {
            path: path.display().to_string(),
            reason: error.to_string(),
        })?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| ScanError::Metadata {
            path: path.display().to_string(),
            reason: error.to_string(),
        })?;
    Ok(FileStamp {
        modified_ms: u64::try_from(modified.as_millis()).unwrap_or(u64::MAX),
        size: metadata.len(),
    })
}

/// The planned filename for one prediction, with the creator and source blocks applied.
fn plan_filename(
    prediction: &Prediction,
    creator: Option<&str>,
    source: Option<&str>,
    extension: Option<&str>,
) -> String {
    let base = if creator.is_none() && source.is_none() {
        prediction.filename.clone()
    } else {
        UcsFilename::new(prediction.cat_id.as_str(), prediction.fx_name.as_str())
            .with_creator_id(creator.unwrap_or_default())
            .with_source_id(source.unwrap_or_default())
            .build()
            .unwrap_or_else(|_| prediction.filename.clone())
    };
    match extension {
        Some(extension) if !extension.is_empty() && !base.is_empty() => {
            format!("{base}.{extension}")
        }
        _ => base,
    }
}

/// The extension of a path held as a string, without the dot.
fn extension_of(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use slate_engine::SlateFields;

    use super::*;

    fn prediction() -> Prediction {
        Prediction {
            text: "door creak".to_string(),
            description: "door creak".to_string(),
            cat_id: "DOORCreak".to_string(),
            category: "DOORS".to_string(),
            subcategory: "CREAK".to_string(),
            cat_short: "Creak".to_string(),
            category_full: "DOORS-CREAK".to_string(),
            confidence: 0.71,
            category_confidence: 0.88,
            decision: "confident".to_string(),
            alternatives: Vec::new(),
            categories: Vec::new(),
            fx_name: "Door Creak".to_string(),
            keywords: vec!["Door".to_string(), "Creak".to_string()],
            filename: "DOORCreak_Door Creak_NONE_NONE".to_string(),
            is_unknown: false,
            slate: SlateFields::default(),
        }
    }

    fn row(path: &str, modified_ms: u64) -> ScanRow {
        ScanRow {
            path: path.to_string(),
            modified_ms,
            size: 1,
            transcript: "door creak".to_string(),
            cat_id: "DOORCreak".to_string(),
            decision: "confident".to_string(),
            confidence: 0.71,
            filename: "DOORCreak_Door Creak_NONE_NONE.wav".to_string(),
            keywords: vec!["Door".to_string()],
            error: None,
        }
    }

    fn request(directory: &Path) -> ScanRequest {
        ScanRequest {
            directory: directory.to_path_buf(),
            creator: None,
            source: None,
            limit: None,
            resume: false,
            state: None,
        }
    }

    /// A predictor that records every batch and answers from a closure.
    struct StubPredictor<F> {
        batches: RefCell<Vec<Vec<String>>>,
        reply: F,
    }

    impl<F> StubPredictor<F>
    where
        F: Fn(&[String]) -> Result<Vec<Prediction>, EngineError>,
    {
        fn new(reply: F) -> Self {
            Self {
                batches: RefCell::new(Vec::new()),
                reply,
            }
        }

        fn batch_sizes(&self) -> Vec<usize> {
            self.batches
                .borrow()
                .iter()
                .map(|batch| batch.len())
                .collect()
        }
    }

    impl<F> Predictor for StubPredictor<F>
    where
        F: Fn(&[String]) -> Result<Vec<Prediction>, EngineError>,
    {
        fn predict(&self, texts: &[String]) -> Result<Vec<Prediction>, EngineError> {
            self.batches.borrow_mut().push(texts.to_vec());
            (self.reply)(texts)
        }
    }

    fn echo(texts: &[String]) -> Result<Vec<Prediction>, EngineError> {
        Ok(texts
            .iter()
            .map(|text| Prediction {
                text: text.clone(),
                ..prediction()
            })
            .collect())
    }

    #[cfg(unix)]
    fn write_wav(path: &Path, frames: usize) {
        let buffer = AudioBuffer::new(16_000, 1, vec![0.0; frames]).expect("buffer");
        std::fs::write(path, slate_audio::encode_pcm16(&buffer)).expect("wav");
    }

    /// Write an executable POSIX shell script that stands in for whisper.
    ///
    /// The bytes are written by a child `sh`, not by this process: a write descriptor held
    /// here would be inherited by any fork another test thread makes, and `execve` then fails
    /// with `ETXTBSY` on the script it is about to run.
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

    #[cfg(unix)]
    const OUTPUT_BASE: &str = "base=''\n\
         prev=''\n\
         for argument in \"$@\"; do\n\
           if [ \"$prev\" = '-of' ]; then base=\"$argument\"; fi\n\
           prev=\"$argument\"\n\
         done\n";

    #[cfg(unix)]
    const WRITE_TRANSCRIPT: &str = "printf '%s' '{\"transcription\":[{\"offsets\":{\"from\":0,\"to\":900},\"text\":\" door creak\"}]}' > \"$base.json\"";

    #[cfg(unix)]
    fn transcriber(directory: &Path, scratch: &Path) -> Transcriber {
        transcriber_with_model(directory, scratch, "models/ggml-base.en.bin")
    }

    #[cfg(unix)]
    fn transcriber_with_model(directory: &Path, scratch: &Path, model: &str) -> Transcriber {
        let binary = fake_whisper(directory, &format!("{OUTPUT_BASE}{WRITE_TRANSCRIPT}"));
        Transcriber::new(
            crate::whisper::WhisperConfig {
                binary,
                model: PathBuf::from(model),
            },
            crate::pipeline::CancelToken::new(),
            scratch,
        )
    }

    fn missing_whisper(scratch: &Path) -> Transcriber {
        Transcriber::new(
            crate::whisper::WhisperConfig {
                binary: PathBuf::from("definitely-not-a-real-binary-xyz"),
                model: PathBuf::from("models/ggml-base.en.bin"),
            },
            crate::pipeline::CancelToken::new(),
            scratch,
        )
    }

    #[test]
    fn a_row_reports_whether_it_failed() {
        assert!(!row("a.wav", 1).is_failed());

        let failed = ScanRow {
            error: Some("bad".to_string()),
            ..row("a.wav", 1)
        };

        assert!(failed.is_failed());
    }

    #[test]
    fn a_state_document_is_written_at_the_current_version() {
        let state = ScanState::new("models/ggml-base.en.bin", vec![row("a.wav", 1)]);

        assert_eq!(state.state_version, STATE_VERSION);
        assert_eq!(state.model, "models/ggml-base.en.bin");
        assert_eq!(state.rows.len(), 1);
    }

    #[test]
    fn a_row_cache_key_carries_the_path_the_stamp_and_the_model() {
        let key = row("a.wav", 7).cache_key("models/ggml-small.en.bin");

        assert_eq!(key.path, "a.wav");
        assert_eq!(key.modified_ms, 7);
        assert_eq!(key.size, 1);
        assert_eq!(key.model, "models/ggml-small.en.bin");
    }

    #[test]
    fn a_cache_key_differs_when_any_part_differs() {
        let base = row("a.wav", 7).cache_key("base.en");

        assert_ne!(base, row("b.wav", 7).cache_key("base.en"));
        assert_ne!(base, row("a.wav", 8).cache_key("base.en"));
        assert_ne!(
            base,
            ScanRow {
                size: 2,
                ..row("a.wav", 7)
            }
            .cache_key("base.en")
        );
        assert_ne!(base, row("a.wav", 7).cache_key("small.en"));
    }

    #[test]
    fn the_cache_keys_of_a_document_use_its_own_model() {
        let state = ScanState::new("small.en", vec![row("a.wav", 7), row("b.wav", 8)]);

        let keys = state.cache_keys();

        assert_eq!(keys.len(), 2);
        assert!(keys.contains(&row("a.wav", 7).cache_key("small.en")));
        assert!(!keys.contains(&row("a.wav", 7).cache_key("base.en")));
    }

    #[test]
    fn the_state_path_replaces_the_output_extension() {
        assert_eq!(
            state_path(Path::new("/tmp/plan.csv")),
            PathBuf::from("/tmp/plan.state.json")
        );
        assert_eq!(
            state_path(Path::new("/tmp/plan")),
            PathBuf::from("/tmp/plan.state.json")
        );
    }

    #[test]
    fn a_missing_state_file_is_not_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let state = read_state(&dir.path().join("absent.state.json")).expect("read");

        assert!(state.is_none());
    }

    #[test]
    fn a_state_file_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("plan.state.json");
        let state = ScanState::new("models/ggml-base.en.bin", vec![row("a.wav", 7)]);

        write_state(&path, &state).expect("write");

        assert_eq!(read_state(&path).expect("read"), Some(state));
    }

    #[test]
    fn a_state_file_from_a_future_version_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("plan.state.json");
        std::fs::write(&path, br#"{"state_version":3,"rows":[]}"#).expect("write");

        let error = read_state(&path).expect_err("future version");

        assert!(
            matches!(&error, ScanError::State { reason, .. } if reason.contains("state_version 3")),
            "got {error:?}"
        );
    }

    #[test]
    fn a_state_file_from_version_one_is_refused_by_the_version_gate() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("plan.state.json");
        std::fs::write(&path, br#"{"state_version":1,"rows":[]}"#).expect("write");

        let error = read_state(&path).expect_err("old version");

        assert!(
            matches!(&error, ScanError::State { reason, .. } if reason.contains("state_version 1")),
            "got {error:?}"
        );
    }

    #[test]
    fn a_state_file_that_is_not_json_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("plan.state.json");
        std::fs::write(&path, b"{").expect("write");

        let error = read_state(&path).expect_err("malformed");

        assert!(matches!(error, ScanError::State { .. }), "got {error:?}");
    }

    #[test]
    fn a_state_file_that_cannot_be_written_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("absent").join("plan.state.json");

        let error =
            write_state(&path, &ScanState::new("base.en", Vec::new())).expect_err("missing dir");

        assert!(matches!(error, ScanError::State { .. }), "got {error:?}");
    }

    #[test]
    fn clearing_a_state_file_removes_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("plan.state.json");
        write_state(&path, &ScanState::new("base.en", vec![row("a.wav", 7)])).expect("write");

        let removed = clear_state(&path).expect("clear");

        assert!(removed);
        assert!(!path.exists(), "{} must be gone", path.display());
    }

    #[test]
    fn clearing_a_state_file_that_is_not_there_is_not_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let removed = clear_state(&dir.path().join("absent.state.json")).expect("clear");

        assert!(!removed);
    }

    #[test]
    fn clearing_a_state_path_that_cannot_be_removed_is_a_state_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let error = clear_state(dir.path()).expect_err("a directory is not a state file");

        assert!(matches!(error, ScanError::State { .. }), "got {error:?}");
    }

    #[test]
    fn a_file_stamp_reads_the_time_and_the_size() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("take.wav");
        std::fs::write(&path, b"12345").expect("write");
        let file = std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open");
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
            .expect("set time");

        let stamp = file_stamp(&path).expect("stamp");

        assert_eq!(stamp.modified_ms, 1_700_000_000_000);
        assert_eq!(stamp.size, 5);
    }

    #[test]
    fn a_file_stamp_of_a_missing_file_is_a_metadata_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let error = file_stamp(&dir.path().join("absent.wav")).expect_err("missing");

        assert!(matches!(error, ScanError::Metadata { .. }), "got {error:?}");
    }

    #[test]
    fn a_filename_without_ids_keeps_the_engine_name() {
        let name = plan_filename(&prediction(), None, None, Some("wav"));

        assert_eq!(name, "DOORCreak_Door Creak_NONE_NONE.wav");
    }

    #[test]
    fn a_filename_with_ids_is_rebuilt() {
        let name = plan_filename(
            &prediction(),
            Some("MKH416"),
            Some("ThickAsThieves"),
            Some("wav"),
        );

        assert_eq!(name, "DOORCreak_Door Creak_MKH416_ThickAsThieves.wav");
    }

    #[test]
    fn a_filename_with_one_id_fills_the_other_with_none() {
        let name = plan_filename(&prediction(), Some("MKH416"), None, None);

        assert_eq!(name, "DOORCreak_Door Creak_MKH416_NONE");
    }

    #[test]
    fn a_filename_without_an_extension_has_none() {
        let name = plan_filename(&prediction(), None, None, None);

        assert_eq!(name, "DOORCreak_Door Creak_NONE_NONE");
    }

    #[test]
    fn a_filename_falls_back_to_the_engine_name_when_the_fx_name_is_empty() {
        let empty = Prediction {
            fx_name: String::new(),
            ..prediction()
        };

        let name = plan_filename(&empty, Some("MKH416"), Some("Thieves"), Some("wav"));

        assert_eq!(name, "DOORCreak_Door Creak_NONE_NONE.wav");
    }

    #[test]
    fn an_extension_is_read_from_the_path() {
        assert_eq!(extension_of("/tmp/take.WAV").as_deref(), Some("WAV"));
        assert_eq!(extension_of("/tmp/take"), None);
    }

    #[test]
    fn a_missing_directory_is_an_audio_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let transcriber = missing_whisper(scratch.path());
        let predictor = StubPredictor::new(echo);

        let error = run_scan(
            &request(&dir.path().join("absent")),
            &transcriber,
            &predictor,
            &mut |_| {},
        )
        .expect_err("missing directory");

        assert!(
            matches!(error, ScanError::Audio(AudioError::NotADirectory { .. })),
            "got {error:?}"
        );
    }

    #[test]
    fn an_empty_folder_produces_no_rows() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let transcriber = missing_whisper(scratch.path());
        let predictor = StubPredictor::new(echo);

        let outcome =
            run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {}).expect("scan");

        assert!(outcome.rows().is_empty());
        assert_eq!(outcome.scanned(), 0);
        assert_eq!(outcome.skipped(), 0);
        assert!(!outcome.has_failures());
        assert!(predictor.batch_sizes().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn every_file_gets_a_prediction() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        write_wav(&dir.path().join("b.wav"), 3_200);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let mut events = Vec::new();

        let outcome = run_scan(
            &request(dir.path()),
            &transcriber,
            &predictor,
            &mut |event| {
                events.push(event);
            },
        )
        .expect("scan");

        assert_eq!(outcome.rows().len(), 2);
        assert_eq!(outcome.scanned(), 2);
        assert_eq!(outcome.skipped(), 0);
        assert_eq!(outcome.model(), "models/ggml-base.en.bin");
        assert!(!outcome.has_failures());
        let first = &outcome.rows()[0];
        assert!(first.path.ends_with("a.wav"), "got {}", first.path);
        assert_eq!(first.transcript, "door creak");
        assert_eq!(first.cat_id, "DOORCreak");
        assert_eq!(first.decision, "confident");
        assert_eq!(first.filename, "DOORCreak_Door Creak_NONE_NONE.wav");
        assert_eq!(
            first.keywords,
            vec!["Door".to_string(), "Creak".to_string()]
        );
        assert_eq!(predictor.batch_sizes(), vec![2]);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Progress::Transcribed { .. }))
                .count(),
            2
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_file_becomes_a_row_and_the_run_continues() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        std::fs::write(dir.path().join("a.wav"), b"RIFF\xff\xff\xff\xffWAVEfmt ").expect("junk");
        write_wav(&dir.path().join("b.wav"), 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);

        let outcome =
            run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {}).expect("scan");

        assert_eq!(outcome.rows().len(), 2);
        assert_eq!(outcome.failed(), 1);
        assert!(outcome.has_failures());
        assert!(outcome.rows()[0].is_failed());
        assert!(!outcome.rows()[1].is_failed());
        assert_eq!(predictor.batch_sizes(), vec![1]);
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_whisper_binary_stops_the_run() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        let transcriber = missing_whisper(scratch.path());
        let predictor = StubPredictor::new(echo);

        let error = run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {})
            .expect_err("no whisper");

        assert!(
            matches!(
                error,
                ScanError::Whisper(TranscribeError::NotInstalled { .. })
            ),
            "got {error:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_limit_stops_the_run_after_that_many_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        for name in ["a.wav", "b.wav", "c.wav"] {
            write_wav(&dir.path().join(name), 1_600);
        }
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let mut request = request(dir.path());
        request.limit = Some(2);

        let outcome = run_scan(&request, &transcriber, &predictor, &mut |_| {}).expect("scan");

        assert_eq!(outcome.scanned(), 3);
        assert_eq!(outcome.rows().len(), 2);
        assert_eq!(predictor.batch_sizes(), vec![2]);
    }

    #[cfg(unix)]
    #[test]
    fn a_limit_of_zero_reaches_no_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let mut request = request(dir.path());
        request.limit = Some(0);

        let outcome = run_scan(&request, &transcriber, &predictor, &mut |_| {}).expect("scan");

        assert!(outcome.rows().is_empty());
        assert_eq!(outcome.scanned(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn predictions_are_sent_in_batches_of_the_documented_size() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        for index in 0..(PREDICT_BATCH + 1) {
            write_wav(&dir.path().join(format!("take-{index:02}.wav")), 160);
        }
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);

        let outcome =
            run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {}).expect("scan");

        assert_eq!(outcome.rows().len(), PREDICT_BATCH + 1);
        assert_eq!(predictor.batch_sizes(), vec![PREDICT_BATCH, 1]);
    }

    #[cfg(unix)]
    #[test]
    fn a_resumed_file_is_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        write_wav(&dir.path().join("b.wav"), 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let state = dir.path().join("plan.state.json");
        let first = run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {})
            .expect("first scan");
        write_state(
            &state,
            &ScanState::new(first.model(), first.rows().to_vec()),
        )
        .expect("write state");
        let mut resumed = request(dir.path());
        resumed.resume = true;
        resumed.state = Some(state);

        let outcome = run_scan(&resumed, &transcriber, &predictor, &mut |_| {}).expect("resume");

        assert_eq!(outcome.skipped(), 2);
        assert_eq!(outcome.rows().len(), 2);
        assert_eq!(
            predictor.batch_sizes(),
            vec![2],
            "a resumed file must not be transcribed or predicted again"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_changed_file_is_transcribed_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let path = dir.path().join("a.wav");
        write_wav(&path, 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let state = dir.path().join("plan.state.json");
        let first = run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {})
            .expect("first scan");
        write_state(
            &state,
            &ScanState::new(first.model(), first.rows().to_vec()),
        )
        .expect("write state");
        let file = std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open");
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
            .expect("set time");
        let mut resumed = request(dir.path());
        resumed.resume = true;
        resumed.state = Some(state);

        let outcome = run_scan(&resumed, &transcriber, &predictor, &mut |_| {}).expect("resume");

        assert_eq!(outcome.skipped(), 0);
        assert_eq!(outcome.rows().len(), 1);
        assert_eq!(outcome.rows()[0].modified_ms, 1_700_000_000_000);
        assert_eq!(predictor.batch_sizes(), vec![1, 1]);
    }

    #[cfg(unix)]
    #[test]
    fn a_resume_with_a_changed_model_transcribes_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        let predictor = StubPredictor::new(echo);
        let state = dir.path().join("plan.state.json");
        let base = transcriber_with_model(dir.path(), scratch.path(), "models/ggml-base.en.bin");
        let first =
            run_scan(&request(dir.path()), &base, &predictor, &mut |_| {}).expect("first scan");
        write_state(
            &state,
            &ScanState::new(first.model(), first.rows().to_vec()),
        )
        .expect("write state");
        let small = transcriber_with_model(dir.path(), scratch.path(), "models/ggml-small.en.bin");
        let mut resumed = request(dir.path());
        resumed.resume = true;
        resumed.state = Some(state);

        let outcome = run_scan(&resumed, &small, &predictor, &mut |_| {}).expect("resume");

        assert_eq!(outcome.skipped(), 0);
        assert_eq!(outcome.model(), "models/ggml-small.en.bin");
        assert_eq!(outcome.rows().len(), 1);
        assert_eq!(predictor.batch_sizes(), vec![1, 1]);
    }

    #[cfg(unix)]
    #[test]
    fn a_resume_with_a_changed_size_transcribes_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let path = dir.path().join("a.wav");
        write_wav(&path, 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let state = dir.path().join("plan.state.json");
        let first = run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {})
            .expect("first scan");
        write_state(
            &state,
            &ScanState::new(first.model(), first.rows().to_vec()),
        )
        .expect("write state");
        write_wav(&path, 3_200);
        let file = std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open");
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
            .expect("set time");
        let mut resumed = request(dir.path());
        resumed.resume = true;
        resumed.state = Some(state);

        let outcome = run_scan(&resumed, &transcriber, &predictor, &mut |_| {}).expect("resume");

        assert_eq!(outcome.skipped(), 0);
        assert_eq!(predictor.batch_sizes(), vec![1, 1]);
    }

    #[cfg(unix)]
    #[test]
    fn a_re_run_file_replaces_its_previous_row() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        let changed = dir.path().join("a.wav");
        write_wav(&changed, 1_600);
        write_wav(&dir.path().join("b.wav"), 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let state = dir.path().join("plan.state.json");
        let first = run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {})
            .expect("first scan");
        write_state(
            &state,
            &ScanState::new(first.model(), first.rows().to_vec()),
        )
        .expect("write state");
        let file = std::fs::File::options()
            .write(true)
            .open(&changed)
            .expect("open");
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
            .expect("set time");
        let mut resumed = request(dir.path());
        resumed.resume = true;
        resumed.state = Some(state);

        let outcome = run_scan(&resumed, &transcriber, &predictor, &mut |_| {}).expect("resume");

        assert_eq!(outcome.skipped(), 1);
        assert_eq!(outcome.rows().len(), 2);
        let rows: Vec<&ScanRow> = outcome
            .rows()
            .iter()
            .filter(|row| row.path.ends_with("a.wav"))
            .collect();
        assert_eq!(rows.len(), 1, "a re-run file must have exactly one row");
        assert_eq!(rows[0].modified_ms, 1_700_000_000_000);
    }

    #[cfg(unix)]
    #[test]
    fn a_resume_without_a_state_file_starts_from_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let mut resumed = request(dir.path());
        resumed.resume = true;
        resumed.state = Some(dir.path().join("plan.state.json"));

        let outcome = run_scan(&resumed, &transcriber, &predictor, &mut |_| {}).expect("resume");

        assert_eq!(outcome.skipped(), 0);
        assert_eq!(outcome.rows().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_resume_with_a_future_state_version_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        let state = dir.path().join("plan.state.json");
        std::fs::write(&state, br#"{"state_version":9,"rows":[]}"#).expect("write");
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(echo);
        let mut resumed = request(dir.path());
        resumed.resume = true;
        resumed.state = Some(state);

        let error =
            run_scan(&resumed, &transcriber, &predictor, &mut |_| {}).expect_err("future version");

        assert!(matches!(error, ScanError::State { .. }), "got {error:?}");
    }

    #[cfg(unix)]
    #[test]
    fn an_engine_failure_stops_the_run() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(|_| Err(EngineError::Transport("closed".to_string())));

        let error = run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {})
            .expect_err("engine down");

        assert!(
            matches!(error, ScanError::Engine(EngineError::Transport(_))),
            "got {error:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_short_prediction_batch_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scratch = tempfile::tempdir().expect("scratch");
        write_wav(&dir.path().join("a.wav"), 1_600);
        write_wav(&dir.path().join("b.wav"), 1_600);
        let transcriber = transcriber(dir.path(), scratch.path());
        let predictor = StubPredictor::new(|texts| Ok(vec![prediction(); texts.len() - 1]));

        let error = run_scan(&request(dir.path()), &transcriber, &predictor, &mut |_| {})
            .expect_err("short batch");

        assert!(
            matches!(
                error,
                ScanError::PredictionCount {
                    expected: 2,
                    found: 1
                }
            ),
            "got {error:?}"
        );
    }
}
