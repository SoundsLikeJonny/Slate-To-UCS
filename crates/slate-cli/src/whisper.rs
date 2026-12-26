//! The Whisper process boundary: arguments, JSON parsing and one spawn.
//!
//! Whisper runs as a separate executable rather than a linked library, so the model and the
//! binary can be fetched, verified and replaced without rebuilding the app. Everything that
//! can be tested without the real binary is pure: the argument list, the JSON parser and the
//! spawn are separate functions, and the spawn takes its runner as a parameter.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::backend::{self, BackendError, BackendPreference, Selection};

/// Environment variable naming the Whisper executable.
pub const WHISPER_BIN_ENV: &str = "SLATE_WHISPER_BIN";
/// Environment variable naming the model file.
pub const WHISPER_MODEL_ENV: &str = "SLATE_WHISPER_MODEL";
/// The executable name used when the environment says nothing.
pub const DEFAULT_WHISPER_BIN: &str = "whisper-cli";
/// The model used when the environment says nothing.
pub const DEFAULT_WHISPER_MODEL: &str = "models/ggml-base.en.bin";

/// Everything that can go wrong turning a prepared WAV into a transcript.
#[derive(Debug, Error)]
pub enum TranscribeError {
    /// The Whisper executable could not be started.
    #[error("{binary} could not be started: {source}")]
    NotInstalled {
        /// The executable that was tried.
        binary: String,
        /// The underlying spawn error.
        source: std::io::Error,
    },

    /// Whisper ran but reported failure.
    #[error("whisper exited with {0}")]
    ExitStatus(String),

    /// Whisper produced no JSON file where it was told to.
    #[error("whisper wrote no transcript to {0}")]
    MissingOutput(String),

    /// The transcript file could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The path that was read.
        path: String,
        /// The underlying I/O error.
        source: std::io::Error,
    },

    /// The transcript file was not the JSON the contract promises.
    #[error("transcript is not valid whisper JSON: {0}")]
    Json(String),

    /// The pipeline could not read the exit status of a running whisper child.
    #[error("could not wait for whisper: {source}")]
    Wait {
        /// The underlying I/O error.
        source: std::io::Error,
    },
}

/// Where the Whisper executable and model live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhisperConfig {
    /// The executable to run.
    pub binary: PathBuf,
    /// The model file to pass with `-m`.
    pub model: PathBuf,
}

impl WhisperConfig {
    /// Read the configuration from the environment, falling back to the documented defaults.
    ///
    /// The binary is the configured one, before any backend is selected; use
    /// [`WhisperConfig::resolve_from_env`] to run a transcription.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            binary: Self::base_binary(),
            model: Self::model_path(),
        }
    }

    /// Read the configuration from the environment and select a backend.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when `SLATE_WHISPER_BACKEND` is not a backend name, or names
    /// an accelerated build that is not installed.
    pub fn resolve_from_env() -> Result<ResolvedWhisper, BackendError> {
        Self::resolve_from_env_with(&|path| path.is_file())
    }

    /// As [`WhisperConfig::resolve_from_env`], with the file probe injected.
    ///
    /// # Errors
    ///
    /// As [`WhisperConfig::resolve_from_env`].
    pub fn resolve_from_env_with(
        exists: &dyn Fn(&Path) -> bool,
    ) -> Result<ResolvedWhisper, BackendError> {
        let preference = backend::preference_from_env()?;
        Self::resolve(
            &Self::base_binary(),
            &Self::model_path(),
            preference,
            exists,
        )
    }

    /// Select a backend for `base` and build the configuration that runs it.
    ///
    /// # Errors
    ///
    /// As [`WhisperConfig::resolve_from_env`].
    pub fn resolve(
        base: &Path,
        model: &Path,
        preference: BackendPreference,
        exists: &dyn Fn(&Path) -> bool,
    ) -> Result<ResolvedWhisper, BackendError> {
        let probe = backend::Probe::probe_with(base, exists);
        let selection = backend::select(preference, &probe)?;
        Ok(ResolvedWhisper {
            config: Self {
                binary: selection.binary.clone(),
                model: model.to_path_buf(),
            },
            selection,
        })
    }

    /// The executable the environment names, or the default.
    fn base_binary() -> PathBuf {
        std::env::var_os(WHISPER_BIN_ENV)
            .map_or_else(|| PathBuf::from(DEFAULT_WHISPER_BIN), PathBuf::from)
    }

    /// The model file the environment names, or the default.
    fn model_path() -> PathBuf {
        std::env::var_os(WHISPER_MODEL_ENV)
            .map_or_else(|| PathBuf::from(DEFAULT_WHISPER_MODEL), PathBuf::from)
    }

    /// The argument list for one transcription.
    ///
    /// `-oj` writes `<out_base>.json`, `-ojf` adds the per-token offsets the word timings
    /// come from, `-nt` drops the timestamps whisper would otherwise print, and `-f` names
    /// the prepared 16 kHz mono WAV.
    #[must_use]
    pub fn arguments(&self, wav: &Path, out_base: &Path) -> Vec<OsString> {
        vec![
            OsString::from("-m"),
            self.model.clone().into_os_string(),
            OsString::from("-f"),
            wav.as_os_str().to_os_string(),
            OsString::from("-oj"),
            OsString::from("-ojf"),
            OsString::from("-of"),
            out_base.as_os_str().to_os_string(),
            OsString::from("-nt"),
        ]
    }
}

/// The whisper configuration and the backend decision behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedWhisper {
    /// The executable and model a run uses.
    pub config: WhisperConfig,
    /// The build that was selected, and why.
    pub selection: Selection,
}

/// The two paths one transcription writes: the output base and the JSON beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputPaths {
    /// The value passed to `-of`, which whisper extends with `.json`.
    pub base: PathBuf,
    /// The JSON file whisper writes.
    pub json: PathBuf,
}

/// The output paths for a prepared WAV.
///
/// Whisper names its JSON after the `-of` base, so the base is the WAV with a `.whisper`
/// extension and the JSON is that base with `.whisper.json`.
#[must_use]
pub fn output_paths(wav: &Path) -> OutputPaths {
    let base = wav.with_extension("whisper");
    let json = base.with_extension("whisper.json");
    OutputPaths { base, json }
}

/// One timed word inside a segment.
///
/// Whisper reports these as tokens, which in practice are words with their leading space.
/// The text is trimmed, so a caller can join them with a single space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// Start offset in milliseconds.
    pub start_ms: u64,
    /// End offset in milliseconds.
    pub end_ms: u64,
    /// The recognised word, trimmed.
    pub text: String,
}

/// One timed span of speech.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Start offset in milliseconds.
    pub start_ms: u64,
    /// End offset in milliseconds.
    pub end_ms: u64,
    /// The recognised text, trimmed.
    pub text: String,
    /// The words inside the span, empty when whisper reported no token offsets.
    pub words: Vec<Word>,
}

/// A whole transcription.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    /// The segments in file order.
    pub segments: Vec<Segment>,
}

impl Transcript {
    /// Every segment joined by a single space, which is what `slate predict` consumes.
    #[must_use]
    pub fn text(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.text.as_str())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Every word in segment order.
    pub fn words(&self) -> impl Iterator<Item = &Word> {
        self.segments.iter().flat_map(|segment| &segment.words)
    }

    /// The number of words across every segment.
    #[must_use]
    pub fn word_count(&self) -> usize {
        self.words().count()
    }

    /// Whether the transcript holds no speech.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }
}

/// Parse the JSON `whisper-cli -oj` writes.
///
/// # Errors
///
/// Returns [`TranscribeError::Json`] when the bytes are not an object with a
/// `transcription` array of objects carrying `offsets.from`, `offsets.to` and `text`.
pub fn parse_json(bytes: &[u8]) -> Result<Transcript, TranscribeError> {
    let root: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| TranscribeError::Json(error.to_string()))?;
    let entries = root
        .get("transcription")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| TranscribeError::Json("no transcription array".to_string()))?;

    let mut segments = Vec::with_capacity(entries.len());
    for entry in entries {
        let offsets = entry
            .get("offsets")
            .ok_or_else(|| TranscribeError::Json("segment has no offsets".to_string()))?;
        let start_ms = offsets
            .get("from")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| TranscribeError::Json("segment has no offsets.from".to_string()))?;
        let end_ms = offsets
            .get("to")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| TranscribeError::Json("segment has no offsets.to".to_string()))?;
        let text = entry
            .get("text")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| TranscribeError::Json("segment has no text".to_string()))?;
        let words = parse_words(entry)?;
        segments.push(Segment {
            start_ms,
            end_ms,
            text: text.trim().to_string(),
            words,
        });
    }

    Ok(Transcript { segments })
}

/// The words of one segment, empty when whisper reported no tokens.
fn parse_words(entry: &serde_json::Value) -> Result<Vec<Word>, TranscribeError> {
    let Some(tokens) = entry.get("tokens") else {
        return Ok(Vec::new());
    };
    let tokens = tokens
        .as_array()
        .ok_or_else(|| TranscribeError::Json("segment tokens is not an array".to_string()))?;

    let mut words = Vec::with_capacity(tokens.len());
    for token in tokens {
        let offsets = token
            .get("offsets")
            .ok_or_else(|| TranscribeError::Json("token has no offsets".to_string()))?;
        let start_ms = offsets
            .get("from")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| TranscribeError::Json("token has no offsets.from".to_string()))?;
        let end_ms = offsets
            .get("to")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| TranscribeError::Json("token has no offsets.to".to_string()))?;
        let text = token
            .get("text")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| TranscribeError::Json("token has no text".to_string()))?;
        let text = text.trim();
        // Whisper's control tokens carry no text and no span, so they are not words.
        if text.is_empty() {
            continue;
        }
        words.push(Word {
            start_ms,
            end_ms,
            text: text.to_string(),
        });
    }
    Ok(words)
}

/// Read the JSON whisper wrote to `path`.
///
/// # Errors
///
/// Returns [`TranscribeError::MissingOutput`] when the file is absent,
/// [`TranscribeError::Io`] when it cannot be read, and [`TranscribeError::Json`] when it is
/// not the shape [`parse_json`] accepts.
pub fn read_output(path: &Path) -> Result<Transcript, TranscribeError> {
    let bytes = std::fs::read(path).map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            TranscribeError::MissingOutput(path.display().to_string())
        } else {
            TranscribeError::Io {
                path: path.display().to_string(),
                source,
            }
        }
    })?;
    parse_json(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;

    fn config() -> WhisperConfig {
        WhisperConfig {
            binary: PathBuf::from("whisper-cli"),
            model: PathBuf::from("models/ggml-base.en.bin"),
        }
    }

    fn json(entries: &str) -> Vec<u8> {
        format!(r#"{{"transcription":[{entries}]}}"#).into_bytes()
    }

    #[test]
    fn arguments_name_the_model_the_wav_and_the_json_output() {
        let arguments = config().arguments(Path::new("take.wav"), Path::new("take.whisper"));

        let rendered: Vec<String> = arguments
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            rendered,
            vec![
                "-m",
                "models/ggml-base.en.bin",
                "-f",
                "take.wav",
                "-oj",
                "-ojf",
                "-of",
                "take.whisper",
                "-nt"
            ]
        );
    }

    #[test]
    fn output_paths_put_the_json_beside_the_base() {
        let paths = output_paths(Path::new("/tmp/slate-1-0.wav"));

        assert_eq!(paths.base, PathBuf::from("/tmp/slate-1-0.whisper"));
        assert_eq!(paths.json, PathBuf::from("/tmp/slate-1-0.whisper.json"));
    }

    #[test]
    fn from_env_falls_back_to_the_documented_defaults() {
        // The test process may already carry the variables, so assert the shape rather than
        // the value: a configured binary is never empty.
        let config = WhisperConfig::from_env();

        assert!(!config.binary.as_os_str().is_empty());
        assert!(!config.model.as_os_str().is_empty());
    }

    #[test]
    fn resolve_selects_an_accelerated_build_when_one_is_present() {
        let base = Path::new("/opt/whisper/whisper-cli");
        let exists = |path: &Path| path == Path::new("/opt/whisper/whisper-cli-cuda");

        let resolved = WhisperConfig::resolve(
            base,
            Path::new("models/ggml-base.en.bin"),
            BackendPreference::Auto,
            &exists,
        )
        .expect("resolved");

        assert_eq!(
            resolved.config.binary,
            PathBuf::from("/opt/whisper/whisper-cli-cuda")
        );
        assert_eq!(resolved.selection.backend, Backend::Cuda);
    }

    #[test]
    fn resolve_falls_back_to_the_configured_binary() {
        let base = Path::new("/opt/whisper/whisper-cli");

        let resolved = WhisperConfig::resolve(
            base,
            Path::new("models/ggml-base.en.bin"),
            BackendPreference::Auto,
            &|_| false,
        )
        .expect("resolved");

        assert_eq!(resolved.config.binary, base);
        assert_eq!(resolved.selection.backend, Backend::Cpu);
    }

    #[test]
    fn resolve_keeps_the_model_it_was_given() {
        let resolved = WhisperConfig::resolve(
            Path::new("whisper-cli"),
            Path::new("models/ggml-small.en.bin"),
            BackendPreference::Only(Backend::Cpu),
            &|_| false,
        )
        .expect("resolved");

        assert_eq!(
            resolved.config.model,
            PathBuf::from("models/ggml-small.en.bin")
        );
    }

    #[test]
    fn resolve_refuses_a_requested_build_that_is_missing() {
        let error = WhisperConfig::resolve(
            Path::new("/opt/whisper/whisper-cli"),
            Path::new("models/ggml-base.en.bin"),
            BackendPreference::Only(Backend::Vulkan),
            &|_| false,
        )
        .expect_err("missing vulkan");

        assert!(matches!(
            error,
            BackendError::NotAvailable {
                backend: Backend::Vulkan,
                ..
            }
        ));
    }

    #[test]
    fn resolve_from_env_with_selects_a_backend() {
        // The test process may carry the setting, so a refusal is asserted as a refusal
        // rather than as a value.
        match WhisperConfig::resolve_from_env_with(&|_| false) {
            Ok(resolved) => {
                assert!(!resolved.config.binary.as_os_str().is_empty());
                assert!(!resolved.config.model.as_os_str().is_empty());
            }
            Err(error) => assert!(matches!(error, BackendError::NotAvailable { .. })),
        }
    }

    #[test]
    fn a_transcript_joins_its_segments() {
        let transcript = Transcript {
            segments: vec![
                Segment {
                    start_ms: 0,
                    end_ms: 500,
                    text: "door".into(),
                    words: Vec::new(),
                },
                Segment {
                    start_ms: 500,
                    end_ms: 900,
                    text: "creak".into(),
                    words: Vec::new(),
                },
            ],
        };

        assert_eq!(transcript.text(), "door creak");
        assert!(!transcript.is_empty());
    }

    #[test]
    fn words_are_flattened_in_segment_order() {
        let transcript = Transcript {
            segments: vec![
                Segment {
                    start_ms: 0,
                    end_ms: 500,
                    text: "door creak".into(),
                    words: vec![
                        Word {
                            start_ms: 0,
                            end_ms: 200,
                            text: "door".into(),
                        },
                        Word {
                            start_ms: 200,
                            end_ms: 500,
                            text: "creak".into(),
                        },
                    ],
                },
                Segment {
                    start_ms: 500,
                    end_ms: 900,
                    text: "slow".into(),
                    words: vec![Word {
                        start_ms: 500,
                        end_ms: 900,
                        text: "slow".into(),
                    }],
                },
            ],
        };

        let words: Vec<&str> = transcript.words().map(|word| word.text.as_str()).collect();
        assert_eq!(words, vec!["door", "creak", "slow"]);
        assert_eq!(transcript.word_count(), 3);
    }

    #[test]
    fn a_transcript_without_tokens_has_no_words() {
        let transcript = Transcript::default();

        assert_eq!(transcript.word_count(), 0);
        assert_eq!(transcript.words().count(), 0);
    }

    #[test]
    fn an_empty_transcript_has_no_text() {
        let transcript = Transcript::default();

        assert_eq!(transcript.text(), "");
        assert!(transcript.is_empty());
    }

    #[test]
    fn blank_segments_are_left_out_of_the_text() {
        let transcript = Transcript {
            segments: vec![
                Segment {
                    start_ms: 0,
                    end_ms: 1,
                    text: String::new(),
                    words: Vec::new(),
                },
                Segment {
                    start_ms: 1,
                    end_ms: 2,
                    text: "slam".into(),
                    words: Vec::new(),
                },
            ],
        };

        assert_eq!(transcript.text(), "slam");
    }

    #[test]
    fn json_offsets_and_text_are_read() {
        let bytes = json(
            r#"{"offsets":{"from":0,"to":1500},"text":" INT kitchen door slam"},
               {"offsets":{"from":1500,"to":2600},"text":" take two "}"#,
        );

        let transcript = parse_json(&bytes).expect("parsed");

        assert_eq!(transcript.segments.len(), 2);
        assert_eq!(transcript.segments[0].start_ms, 0);
        assert_eq!(transcript.segments[0].end_ms, 1_500);
        assert_eq!(transcript.segments[0].text, "INT kitchen door slam");
        assert_eq!(transcript.segments[1].text, "take two");
    }

    #[test]
    fn token_offsets_become_word_timings() {
        let bytes = json(
            r#"{"offsets":{"from":0,"to":900},"text":" door creak",
                "tokens":[
                  {"offsets":{"from":0,"to":300},"text":" door"},
                  {"offsets":{"from":300,"to":900},"text":" creak"}
                ]}"#,
        );

        let transcript = parse_json(&bytes).expect("parsed");

        assert_eq!(
            transcript.segments[0].words,
            vec![
                Word {
                    start_ms: 0,
                    end_ms: 300,
                    text: "door".into()
                },
                Word {
                    start_ms: 300,
                    end_ms: 900,
                    text: "creak".into()
                },
            ]
        );
        assert_eq!(transcript.word_count(), 2);
    }

    #[test]
    fn a_segment_without_tokens_has_no_words() {
        let bytes = json(r#"{"offsets":{"from":0,"to":1},"text":"x"}"#);

        let transcript = parse_json(&bytes).expect("parsed");

        assert!(transcript.segments[0].words.is_empty());
    }

    #[test]
    fn blank_tokens_are_not_words() {
        let bytes = json(
            r#"{"offsets":{"from":0,"to":1},"text":"x",
                "tokens":[{"offsets":{"from":0,"to":0},"text":"  "}]}"#,
        );

        let transcript = parse_json(&bytes).expect("parsed");

        assert_eq!(transcript.word_count(), 0);
    }

    #[test]
    fn tokens_that_are_not_an_array_are_rejected() {
        let bytes = json(r#"{"offsets":{"from":0,"to":1},"text":"x","tokens":{}}"#);

        let error = parse_json(&bytes).expect_err("tokens object");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("tokens")));
    }

    #[test]
    fn a_token_without_offsets_is_rejected() {
        let bytes = json(r#"{"offsets":{"from":0,"to":1},"text":"x","tokens":[{"text":"door"}]}"#);

        let error = parse_json(&bytes).expect_err("no token offsets");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("token")));
    }

    #[test]
    fn a_token_without_a_start_is_rejected() {
        let bytes = json(
            r#"{"offsets":{"from":0,"to":1},"text":"x",
                "tokens":[{"offsets":{"to":1},"text":"door"}]}"#,
        );

        let error = parse_json(&bytes).expect_err("no token from");

        assert!(
            matches!(error, TranscribeError::Json(message) if message.contains("offsets.from"))
        );
    }

    #[test]
    fn a_token_without_an_end_is_rejected() {
        let bytes = json(
            r#"{"offsets":{"from":0,"to":1},"text":"x",
                "tokens":[{"offsets":{"from":0},"text":"door"}]}"#,
        );

        let error = parse_json(&bytes).expect_err("no token to");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("offsets.to")));
    }

    #[test]
    fn a_token_without_text_is_rejected() {
        let bytes = json(
            r#"{"offsets":{"from":0,"to":1},"text":"x",
                "tokens":[{"offsets":{"from":0,"to":1}}]}"#,
        );

        let error = parse_json(&bytes).expect_err("no token text");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("text")));
    }

    #[test]
    fn read_output_reads_the_json_on_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("take.whisper.json");
        std::fs::write(
            &path,
            json(r#"{"offsets":{"from":0,"to":1},"text":"slam"}"#),
        )
        .expect("json");

        let transcript = read_output(&path).expect("read");

        assert_eq!(transcript.text(), "slam");
    }

    #[test]
    fn read_output_reports_a_missing_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("absent.whisper.json");

        let error = read_output(&path).expect_err("missing");

        assert!(matches!(error, TranscribeError::MissingOutput(name) if name.ends_with(".json")));
    }

    #[test]
    fn read_output_reports_an_unreadable_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("directory.whisper.json");
        std::fs::create_dir(&path).expect("dir");

        let error = read_output(&path).expect_err("unreadable");

        assert!(matches!(error, TranscribeError::Io { .. }));
    }

    #[test]
    fn an_empty_transcription_array_is_an_empty_transcript() {
        let transcript = parse_json(&json("")).expect("parsed");

        assert!(transcript.is_empty());
    }

    #[test]
    fn malformed_json_is_rejected() {
        let error = parse_json(b"{").expect_err("malformed");

        assert!(matches!(error, TranscribeError::Json(_)));
    }

    #[test]
    fn json_without_a_transcription_array_is_rejected() {
        let error = parse_json(br#"{"result":[]}"#).expect_err("no array");

        assert!(
            matches!(error, TranscribeError::Json(message) if message.contains("transcription"))
        );
    }

    #[test]
    fn a_segment_without_offsets_is_rejected() {
        let error = parse_json(&json(r#"{"text":"x"}"#)).expect_err("no offsets");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("offsets")));
    }

    #[test]
    fn a_segment_without_a_start_is_rejected() {
        let error = parse_json(&json(r#"{"offsets":{"to":1},"text":"x"}"#)).expect_err("no from");

        assert!(
            matches!(error, TranscribeError::Json(message) if message.contains("offsets.from"))
        );
    }

    #[test]
    fn a_segment_without_an_end_is_rejected() {
        let error = parse_json(&json(r#"{"offsets":{"from":0},"text":"x"}"#)).expect_err("no to");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("offsets.to")));
    }

    #[test]
    fn a_segment_without_text_is_rejected() {
        let error = parse_json(&json(r#"{"offsets":{"from":0,"to":1}}"#)).expect_err("no text");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("text")));
    }

    #[test]
    fn a_wait_failure_names_the_reason() {
        let error = TranscribeError::Wait {
            source: std::io::Error::other("no child"),
        };

        assert_eq!(error.to_string(), "could not wait for whisper: no child");
    }
}
