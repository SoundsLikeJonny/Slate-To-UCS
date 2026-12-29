//! `transcribe` over IPC: one file, decoded to 16 kHz mono and read by whisper.
//!
//! Whisper runs as a separate executable, so the model and the binary can be replaced
//! without rebuilding the window. The prepared WAV is written to a scratch directory and
//! removed when the command returns, so a cancel or a failure leaves nothing behind.
//!
//! A run is registered under its source path while whisper is alive, so [`cancel_transcribe`]
//! can reach the child from another thread while the transcribing thread polls it.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::Serialize;
use thiserror::Error;

use crate::ShellError;

/// How long the transcribing thread waits between two `try_wait` polls.
///
/// This is cancellation latency, not a race fix: the cancel flag is read on every pass, so a
/// cancel is observed within one interval, and no poll can miss a flag that was already set.
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// Environment variable naming the Whisper executable.
pub const WHISPER_BIN_ENV: &str = "SLATE_WHISPER_BIN";
/// Environment variable naming the model file.
pub const WHISPER_MODEL_ENV: &str = "SLATE_WHISPER_MODEL";
/// The executable used when the environment says nothing.
pub const DEFAULT_WHISPER_BIN: &str = "whisper-cli";
/// The model used when the environment says nothing.
pub const DEFAULT_WHISPER_MODEL: &str = "models/ggml-base.en.bin";

/// Keeps two prepared WAVs in one process from sharing a name.
static PREPARED: AtomicU64 = AtomicU64::new(0);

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

    /// Whisper wrote no JSON where it was told to.
    #[error("whisper wrote no transcript to {0}")]
    MissingOutput(String),

    /// A file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The path involved.
        path: String,
        /// The underlying I/O error.
        source: std::io::Error,
    },

    /// The transcript file was not the JSON the contract promises.
    #[error("transcript is not valid whisper JSON: {0}")]
    Json(String),

    /// The recordist cancelled the run before whisper finished.
    #[error("transcription cancelled")]
    Cancelled,
}

/// A lock guard, with a poisoned lock recovered rather than propagated.
///
/// Nothing panics while these locks are held, so poisoning can only come from a panic in an
/// unrelated frame; refusing to cancel afterwards would leave whisper running.
fn recovered<T>(lock: std::sync::LockResult<MutexGuard<'_, T>>) -> MutexGuard<'_, T> {
    match lock {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// One transcription that whisper is still running.
#[derive(Debug)]
struct Running {
    cancelled: AtomicBool,
    child: Mutex<slate_audio::Cancellable>,
}

impl Running {
    /// The child, so a cancel can reach it while the transcribing thread polls it.
    fn child(&self) -> MutexGuard<'_, slate_audio::Cancellable> {
        recovered(self.child.lock())
    }
}

/// The runs in flight, keyed by the source path the recordist sees.
fn registry() -> MutexGuard<'static, HashMap<PathBuf, Arc<Running>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Arc<Running>>>> = OnceLock::new();
    recovered(REGISTRY.get_or_init(|| Mutex::new(HashMap::new())).lock())
}

/// The registry entry for one run, removed when the run ends however it ends.
struct Registration {
    path: PathBuf,
    running: Arc<Running>,
}

impl Registration {
    /// Register a freshly spawned child under `path`.
    fn start(path: &Path, child: slate_audio::Cancellable) -> Self {
        let running = Arc::new(Running {
            cancelled: AtomicBool::new(false),
            child: Mutex::new(child),
        });
        registry().insert(path.to_path_buf(), Arc::clone(&running));
        Self {
            path: path.to_path_buf(),
            running,
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut registry = registry();
        // A second run for the same path replaces the first entry, so only remove the entry
        // this registration inserted.
        if registry
            .get(&self.path)
            .is_some_and(|running| Arc::ptr_eq(running, &self.running))
        {
            registry.remove(&self.path);
        }
    }
}

/// Ask the run for `path` to stop, reporting whether one was in flight.
///
/// The flag is set here and the transcribing thread kills and reaps the child on its next
/// poll, so this returns without waiting for whisper to exit.
pub fn cancel_transcribe(path: &Path) -> bool {
    let running = registry().get(path).map(Arc::clone);
    match running {
        Some(running) => {
            running.cancelled.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

/// One timed span of speech.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Segment {
    /// Start offset in milliseconds.
    pub start_ms: u64,
    /// End offset in milliseconds.
    pub end_ms: u64,
    /// The recognised text, trimmed.
    pub text: String,
}

/// A whole transcription.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Transcript {
    /// The segments in file order.
    pub segments: Vec<Segment>,
}

impl Transcript {
    /// Every segment joined by a single space, which is what `/predict` consumes.
    #[must_use]
    pub fn text(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.text.as_str())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Whether the transcript holds no speech.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }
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
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            binary: std::env::var_os(WHISPER_BIN_ENV)
                .map_or_else(|| PathBuf::from(DEFAULT_WHISPER_BIN), PathBuf::from),
            model: std::env::var_os(WHISPER_MODEL_ENV)
                .map_or_else(|| PathBuf::from(DEFAULT_WHISPER_MODEL), PathBuf::from),
        }
    }

    /// The argument list for one transcription.
    ///
    /// `-oj` writes `<out_base>.json`, `-ojf` adds the per-token offsets, `-nt` drops the
    /// timestamps whisper would otherwise print, and `-f` names the prepared WAV.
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

/// The `-of` base and the JSON whisper writes beside it.
#[must_use]
pub fn output_paths(wav: &Path) -> (PathBuf, PathBuf) {
    let base = wav.with_extension("whisper");
    let json = base.with_extension("whisper.json");
    (base, json)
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
        segments.push(Segment {
            start_ms,
            end_ms,
            text: text.trim().to_string(),
        });
    }

    Ok(Transcript { segments })
}

/// Transcribe one file.
///
/// The run is registered under `path`, so [`cancel_transcribe`] can stop it from another
/// thread.
///
/// # Errors
///
/// Returns [`ShellError::Audio`] when the file cannot be decoded or resampled,
/// [`ShellError::Transcribe`] when whisper cannot run or its output cannot be read, and
/// [`TranscribeError::Cancelled`] when the run was cancelled.
pub fn transcribe_file(path: &Path, scratch: &Path) -> Result<Transcript, ShellError> {
    let file = slate_audio::decode_path(path)?;
    let prepared = file.audio.to_transcription_input()?;
    let unique = PREPARED.fetch_add(1, Ordering::Relaxed);
    let wav = scratch.join(format!("slate-{}-{unique}.wav", std::process::id()));
    slate_audio::write_pcm16(&wav, &prepared)?;

    let outcome = run_whisper(&WhisperConfig::from_env(), path, &wav);

    let _ = std::fs::remove_file(&wav);
    let _ = std::fs::remove_file(output_paths(&wav).1);
    outcome
}

/// Spawn whisper, poll it until it exits or the run is cancelled, and read the JSON it wrote.
fn run_whisper(
    config: &WhisperConfig,
    source: &Path,
    wav: &Path,
) -> Result<Transcript, ShellError> {
    let (base, json) = output_paths(wav);
    let arguments = config.arguments(wav, &base);
    let child = slate_audio::Cancellable::spawn(&config.binary, &arguments).map_err(|source| {
        TranscribeError::NotInstalled {
            binary: config.binary.display().to_string(),
            source,
        }
    })?;
    let registration = Registration::start(source, child);
    let running = Arc::clone(&registration.running);
    let status = loop {
        if running.cancelled.load(Ordering::SeqCst) {
            let _ = running.child().cancel();
            return Err(TranscribeError::Cancelled.into());
        }
        match running.child().try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(POLL_INTERVAL),
            // `try_wait` only fails when the handle cannot be queried, which needs a child
            // this process did not spawn; this one came straight from `spawn`, so the arm is
            // unreachable and is kept to report the error rather than panic if it ever is not.
            Err(source) => {
                return Err(TranscribeError::Io {
                    path: config.binary.display().to_string(),
                    source,
                }
                .into())
            }
        }
    };
    if !status.success() {
        return Err(TranscribeError::ExitStatus(status.to_string()).into());
    }
    let bytes = std::fs::read(&json).map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            TranscribeError::MissingOutput(json.display().to_string())
        } else {
            TranscribeError::Io {
                path: json.display().to_string(),
                source,
            }
        }
    })?;
    Ok(parse_json(&bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let rendered: Vec<String> = config()
            .arguments(Path::new("take.wav"), Path::new("take.whisper"))
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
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
        let (base, json) = output_paths(Path::new("/tmp/slate-1-0.wav"));

        assert_eq!(base, PathBuf::from("/tmp/slate-1-0.whisper"));
        assert_eq!(json, PathBuf::from("/tmp/slate-1-0.whisper.json"));
    }

    #[test]
    fn from_env_falls_back_to_the_documented_defaults() {
        // The test process may carry the variables, so assert the shape rather than the value.
        let config = WhisperConfig::from_env();

        assert!(!config.binary.as_os_str().is_empty());
        assert!(!config.model.as_os_str().is_empty());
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
    fn a_transcript_joins_its_segments() {
        let transcript = Transcript {
            segments: vec![
                Segment {
                    start_ms: 0,
                    end_ms: 500,
                    text: "door".into(),
                },
                Segment {
                    start_ms: 500,
                    end_ms: 900,
                    text: String::new(),
                },
                Segment {
                    start_ms: 900,
                    end_ms: 1_200,
                    text: "creak".into(),
                },
            ],
        };

        assert_eq!(transcript.text(), "door creak");
        assert!(!transcript.is_empty());
    }

    #[test]
    fn an_empty_transcript_has_no_text() {
        let transcript = Transcript::default();

        assert_eq!(transcript.text(), "");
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
    fn a_segment_without_text_is_rejected() {
        let error = parse_json(&json(r#"{"offsets":{"from":0,"to":1}}"#)).expect_err("no text");

        assert!(matches!(error, TranscribeError::Json(message) if message.contains("text")));
    }

    #[test]
    fn a_missing_binary_reports_not_installed() {
        let _spawn = SPAWN_LOCK.lock().expect("spawn lock");
        let dir = tempfile::tempdir().expect("temp dir");
        let config = WhisperConfig {
            binary: dir.path().join("absent-whisper"),
            model: PathBuf::from("models/ggml-base.en.bin"),
        };

        let error = run_whisper(
            &config,
            &dir.path().join("take.wav"),
            &dir.path().join("prepared.wav"),
        )
        .expect_err("missing");

        assert_eq!(error.kind(), "transcribe");
        assert!(
            matches!(
                error,
                ShellError::Transcribe(TranscribeError::NotInstalled { .. })
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_file_that_is_not_audio_reports_the_audio_kind() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("not-audio.wav");
        std::fs::write(&path, b"this is not a container").expect("write");

        let error = transcribe_file(&path, dir.path()).expect_err("not audio");

        assert_eq!(error.kind(), "audio");
    }

    #[cfg(unix)]
    #[test]
    fn a_fake_whisper_writes_the_transcript() {
        use std::os::unix::fs::PermissionsExt;

        let _spawn = SPAWN_LOCK.lock().expect("spawn lock");
        let dir = tempfile::tempdir().expect("temp dir");
        let script = dir.path().join("whisper-cli");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '%s' '{\"transcription\":[{\"offsets\":{\"from\":0,\"to\":900},\"text\":\" door creak\"}]}' > \"$8.json\"\n",
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&script).expect("meta").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).expect("chmod");

        let config = WhisperConfig {
            binary: script,
            model: PathBuf::from("models/ggml-base.en.bin"),
        };
        let source = dir.path().join("take.wav");
        let transcript =
            run_whisper(&config, &source, &dir.path().join("prepared.wav")).expect("transcript");

        assert_eq!(transcript.text(), "door creak");
        assert!(
            !is_registered(&source),
            "a finished run must leave no registry entry for {}",
            source.display()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_whisper_reports_the_exit_status() {
        use std::os::unix::fs::PermissionsExt;

        let _spawn = SPAWN_LOCK.lock().expect("spawn lock");
        let dir = tempfile::tempdir().expect("temp dir");
        let script = dir.path().join("whisper-cli");
        std::fs::write(&script, "#!/bin/sh\nexit 3\n").expect("script");
        let mut permissions = std::fs::metadata(&script).expect("meta").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).expect("chmod");

        let config = WhisperConfig {
            binary: script,
            model: PathBuf::from("models/ggml-base.en.bin"),
        };

        let source = dir.path().join("take.wav");
        let error =
            run_whisper(&config, &source, &dir.path().join("prepared.wav")).expect_err("exit 3");

        assert!(
            matches!(
                error,
                ShellError::Transcribe(TranscribeError::ExitStatus(_))
            ),
            "got {error:?}"
        );
        assert!(
            !is_registered(&source),
            "a failed run must leave no registry entry for {}",
            source.display()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_whisper_that_writes_nothing_reports_the_missing_output() {
        use std::os::unix::fs::PermissionsExt;

        let _spawn = SPAWN_LOCK.lock().expect("spawn lock");
        let dir = tempfile::tempdir().expect("temp dir");
        let script = dir.path().join("whisper-cli");
        std::fs::write(&script, "#!/bin/sh\nexit 0\n").expect("script");
        let mut permissions = std::fs::metadata(&script).expect("meta").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).expect("chmod");

        let config = WhisperConfig {
            binary: script,
            model: PathBuf::from("models/ggml-base.en.bin"),
        };

        let error = run_whisper(
            &config,
            &dir.path().join("take.wav"),
            &dir.path().join("prepared.wav"),
        )
        .expect_err("no json");

        assert!(
            matches!(
                error,
                ShellError::Transcribe(TranscribeError::MissingOutput(_))
            ),
            "got {error:?}"
        );
    }

    /// Serialises the tests that write an executable and spawn it.
    ///
    /// `fork` inherits every open descriptor, so a script another thread is still writing
    /// makes `exec` fail with `ETXTBSY`. Holding this across write, chmod and spawn removes
    /// that window without a retry.
    static SPAWN_LOCK: Mutex<()> = Mutex::new(());

    /// Whether a run is still registered under `path`, which every finished run must clear.
    ///
    /// The registry is process-global and the test binary runs tests in parallel, so the
    /// invariant is per path rather than "the registry is empty".
    fn is_registered(path: &Path) -> bool {
        registry().contains_key(path)
    }

    #[test]
    fn cancelling_an_unknown_path_reports_false() {
        let path = Path::new("/no/such/slate/take.wav");

        let cancelled = cancel_transcribe(path);

        assert!(
            !cancelled,
            "no run was in flight for {}, so the cancel must report false",
            path.display()
        );
    }

    /// Poll for the pid the fake whisper writes, with a bounded deadline.
    fn wait_for_pid(pid_file: &Path) -> u32 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if let Ok(text) = std::fs::read_to_string(pid_file) {
                if let Ok(pid) = text.trim().parse() {
                    return pid;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!(
            "the fake whisper never wrote its pid to {}",
            pid_file.display()
        );
    }

    /// Poll until a run is registered under `path`, with a bounded deadline.
    ///
    /// The child can reach its own registration before the test thread does, so the
    /// ordering is waited for rather than assumed.
    fn wait_until_registered(path: &Path) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if is_registered(path) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no run was registered for {}", path.display());
    }

    /// Poll until the process is gone, with a bounded deadline.
    #[cfg(unix)]
    fn wait_until_gone(pid: u32) {
        let alive = || {
            std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline && alive() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!alive(), "pid {pid} is still alive after the cancel");
    }

    /// Poll until the process is gone, with a bounded deadline.
    #[cfg(windows)]
    fn wait_until_gone(pid: u32) {
        let alive = || {
            let filter = format!("PID eq {pid}");
            std::process::Command::new("tasklist")
                .args(["/FI", &filter, "/NH"])
                .output()
                .is_ok_and(|output| {
                    String::from_utf8_lossy(&output.stdout).contains(&pid.to_string())
                })
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline && alive() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!alive(), "pid {pid} is still alive after the cancel");
    }

    #[cfg(unix)]
    #[test]
    fn a_cancel_kills_a_long_running_whisper_and_leaves_no_child() {
        use std::os::unix::fs::PermissionsExt;

        let _spawn = SPAWN_LOCK.lock().expect("spawn lock");
        let dir = tempfile::tempdir().expect("temp dir");
        let script = dir.path().join("whisper-cli");
        let pid_file = dir.path().join("whisper.pid");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s' \"$$\" > '{}'\nexec sleep 60\n",
                pid_file.display()
            ),
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&script).expect("meta").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).expect("chmod");

        let config = WhisperConfig {
            binary: script,
            model: PathBuf::from("models/ggml-base.en.bin"),
        };
        let source = dir.path().join("take.wav");
        let wav = dir.path().join("prepared.wav");
        let run = {
            let source = source.clone();
            std::thread::spawn(move || run_whisper(&config, &source, &wav))
        };
        let pid = wait_for_pid(&pid_file);
        wait_until_registered(&source);

        let cancelled = cancel_transcribe(&source);
        let error = run
            .join()
            .expect("the run thread panicked")
            .expect_err("cancelled");

        assert!(cancelled, "the run for {} was in flight", source.display());
        assert!(
            matches!(error, ShellError::Transcribe(TranscribeError::Cancelled)),
            "got {error:?}"
        );
        wait_until_gone(pid);
        assert!(
            !is_registered(&source),
            "a cancelled run must leave no registry entry for {}",
            source.display()
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_cancel_kills_a_long_running_whisper_and_leaves_no_child() {
        let _spawn = SPAWN_LOCK.lock().expect("spawn lock");
        let dir = tempfile::tempdir().expect("temp dir");
        let script = dir.path().join("whisper-cli.cmd");
        let pid_file = dir.path().join("whisper.pid");
        // cmd has no pid variable, so the batch asks PowerShell for the pid of its own parent,
        // which is the cmd that `Cancellable` spawned and that the cancel kills.
        std::fs::write(
            &script,
            format!(
                "@echo off\r\npowershell -NoProfile -Command \"(Get-CimInstance Win32_Process \
                 -Filter ('ProcessId=' + $PID)).ParentProcessId | Out-File -Encoding ascii \
                 -NoNewline '{}'\"\r\nping -n 60 127.0.0.1 > NUL\r\n",
                pid_file.display()
            ),
        )
        .expect("script");

        let config = WhisperConfig {
            binary: script,
            model: PathBuf::from("models/ggml-base.en.bin"),
        };
        let source = dir.path().join("take.wav");
        let wav = dir.path().join("prepared.wav");
        let run = {
            let source = source.clone();
            std::thread::spawn(move || run_whisper(&config, &source, &wav))
        };
        let pid = wait_for_pid(&pid_file);
        wait_until_registered(&source);

        let cancelled = cancel_transcribe(&source);
        let error = run
            .join()
            .expect("the run thread panicked")
            .expect_err("cancelled");

        assert!(cancelled, "the run for {} was in flight", source.display());
        assert!(
            matches!(error, ShellError::Transcribe(TranscribeError::Cancelled)),
            "got {error:?}"
        );
        wait_until_gone(pid);
        assert!(
            !is_registered(&source),
            "a cancelled run must leave no registry entry for {}",
            source.display()
        );
    }
}
