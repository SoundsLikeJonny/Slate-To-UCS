//! Optional ffmpeg fallback for containers `symphonia` does not read.
//!
//! The feature is off by default and ffmpeg is never required: a build without it decodes the
//! containers [`crate::AudioFormat`] lists and refuses the rest with a message naming them. A
//! build with it hands an unrecognised container to the ffmpeg binary and decodes the WAVE that
//! comes back, so a recorder's `.m4a`, `.caf` or `.w64` take opens without a second tool. The
//! binary is named by [`FFMPEG_ENV`] or looked up as [`FFMPEG_BINARY`] on `PATH`; a missing
//! binary is an error naming both, never a panic and never a silent fallback.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::decode::{decode, DecodedFile};
use crate::error::AudioError;
use crate::wav;

/// The environment variable that names the ffmpeg binary.
pub const FFMPEG_ENV: &str = "SLATE_FFMPEG";

/// The binary looked up on `PATH` when [`FFMPEG_ENV`] is unset.
pub const FFMPEG_BINARY: &str = "ffmpeg";

/// Decode a file, handing a container this build does not recognise to `fallback`.
///
/// `extension` is the file's extension without the dot, when it has one. It is consulted only
/// when the header names no container.
///
/// # Errors
///
/// Returns everything [`decode`] returns, plus [`AudioError::FfmpegUnavailable`] when the
/// fallback's binary cannot be started and [`AudioError::FfmpegFailed`] when it exits non-zero
/// or writes something that is not WAVE.
pub fn decode_with_fallback(
    bytes: &[u8],
    extension: Option<&str>,
    fallback: &FfmpegFallback,
) -> Result<DecodedFile, AudioError> {
    match decode(bytes, extension) {
        Err(AudioError::UnknownContainer { .. }) => decode(&fallback.to_wav(bytes)?, Some("wav")),
        other => other,
    }
}

/// Decode an audio file from disk, handing an unrecognised container to `fallback`.
///
/// The file is read into memory, so one larger than [`crate::MAX_DECODE_BYTES`] is refused
/// rather than exhausting memory.
///
/// # Errors
///
/// Returns [`AudioError::Io`] when the file cannot be read,
/// [`AudioError::FileTooLarge`] when it is past the decode limit, and everything
/// [`decode_with_fallback`] returns.
pub fn decode_path_with_fallback(
    path: impl AsRef<Path>,
    fallback: &FfmpegFallback,
) -> Result<DecodedFile, AudioError> {
    let path = path.as_ref();
    let bytes = wav::read_bounded(path)?;
    let extension = path.extension().and_then(std::ffi::OsStr::to_str);
    decode_with_fallback(&bytes, extension, fallback)
}

/// Converts a container this build does not read into WAVE through ffmpeg.
pub struct FfmpegFallback {
    binary: PathBuf,
    runner: Box<dyn CommandRunner>,
}

impl FfmpegFallback {
    /// A fallback that runs `binary` as a real process.
    #[must_use]
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self::with_runner(binary, Box::new(SystemRunner))
    }

    /// A fallback that runs the binary [`FFMPEG_ENV`] names, or [`FFMPEG_BINARY`] on `PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        Self::new(binary_from(std::env::var_os(FFMPEG_ENV)))
    }

    /// A fallback that runs `binary` through an injected runner.
    #[must_use]
    pub fn with_runner(binary: impl Into<PathBuf>, runner: Box<dyn CommandRunner>) -> Self {
        Self {
            binary: binary.into(),
            runner,
        }
    }

    /// The binary this fallback runs.
    #[must_use]
    pub fn binary(&self) -> &Path {
        &self.binary
    }

    /// Convert `bytes` to a 16-bit WAVE stream.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::FfmpegUnavailable`] when the binary cannot be started and
    /// [`AudioError::FfmpegFailed`] when it exits non-zero.
    pub fn to_wav(&self, bytes: &[u8]) -> Result<Vec<u8>, AudioError> {
        self.runner.run(&self.binary, &wav_arguments(), bytes)
    }
}

/// The binary a fallback runs, given the value of [`FFMPEG_ENV`].
fn binary_from(value: Option<OsString>) -> PathBuf {
    value.map_or_else(|| PathBuf::from(FFMPEG_BINARY), PathBuf::from)
}

/// The ffmpeg arguments that turn any input on standard input into WAVE on standard output.
fn wav_arguments() -> Vec<OsString> {
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-i",
        "pipe:0",
        "-f",
        "wav",
        "-acodec",
        "pcm_s16le",
        "pipe:1",
    ]
    .into_iter()
    .map(OsString::from)
    .collect()
}

/// Runs an external command, so a test never needs the real binary.
pub trait CommandRunner {
    /// Run `program` with `arguments`, writing `stdin` to its standard input and returning its
    /// standard output.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::FfmpegUnavailable`] when the program cannot be started and
    /// [`AudioError::FfmpegFailed`] when it exits non-zero.
    fn run(
        &self,
        program: &Path,
        arguments: &[OsString],
        stdin: &[u8],
    ) -> Result<Vec<u8>, AudioError>;
}

/// The runner that starts a real process.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(
        &self,
        program: &Path,
        arguments: &[OsString],
        stdin: &[u8],
    ) -> Result<Vec<u8>, AudioError> {
        let mut child = Command::new(program)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| unavailable(program, &error))?;
        let mut pipe = child.stdin.take().ok_or_else(|| AudioError::FfmpegFailed {
            detail: format!("{} did not open its standard input", program.display()),
        })?;
        // A whole take does not fit in a pipe buffer, so the input is written while the output
        // is drained rather than before it.
        let output = std::thread::scope(|scope| {
            scope.spawn(move || {
                let _ = pipe.write_all(stdin);
            });
            child.wait_with_output()
        })
        .map_err(|error| AudioError::FfmpegFailed {
            detail: error.to_string(),
        })?;
        if !output.status.success() {
            return Err(AudioError::FfmpegFailed {
                detail: format!(
                    "{} exited with {}: {}",
                    program.display(),
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        Ok(output.stdout)
    }
}

/// Map a failed spawn to the error that names the binary and the setting.
fn unavailable(program: &Path, error: &std::io::Error) -> AudioError {
    AudioError::FfmpegUnavailable {
        binary: program.display().to_string(),
        setting: FFMPEG_ENV,
        detail: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::buffer::AudioBuffer;
    use crate::decode::AudioFormat;
    use crate::wav::encode_pcm16;

    type Call = (PathBuf, Vec<OsString>, Vec<u8>);

    #[derive(Clone, Default)]
    struct Recorder {
        calls: Rc<RefCell<Vec<Call>>>,
        reply: Option<Vec<u8>>,
    }

    impl Recorder {
        fn replying(reply: Vec<u8>) -> Self {
            Self {
                calls: Rc::default(),
                reply: Some(reply),
            }
        }
    }

    impl CommandRunner for Recorder {
        fn run(
            &self,
            program: &Path,
            arguments: &[OsString],
            stdin: &[u8],
        ) -> Result<Vec<u8>, AudioError> {
            self.calls.borrow_mut().push((
                program.to_path_buf(),
                arguments.to_vec(),
                stdin.to_vec(),
            ));
            self.reply.clone().ok_or_else(|| AudioError::FfmpegFailed {
                detail: "no reply".to_string(),
            })
        }
    }

    fn wav_bytes() -> Vec<u8> {
        let audio = AudioBuffer::new(48_000, 2, vec![0.25; 48_000]).expect("buffer");
        encode_pcm16(&audio)
    }

    fn fallback(recorder: Recorder) -> (FfmpegFallback, Rc<RefCell<Vec<Call>>>) {
        let calls = Rc::clone(&recorder.calls);
        (
            FfmpegFallback::with_runner("/opt/ffmpeg", Box::new(recorder)),
            calls,
        )
    }

    #[test]
    fn the_fallback_runs_the_configured_binary_with_the_wav_arguments() {
        let (fallback, calls) = fallback(Recorder::replying(b"wav".to_vec()));

        let output = fallback.to_wav(b"input").expect("converted");

        assert_eq!(output, b"wav");
        assert_eq!(fallback.binary(), Path::new("/opt/ffmpeg"));
        let calls = calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, PathBuf::from("/opt/ffmpeg"));
        assert_eq!(calls[0].2, b"input");
        let arguments: Vec<&str> = calls[0].1.iter().filter_map(|a| a.to_str()).collect();
        assert_eq!(
            arguments,
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-i",
                "pipe:0",
                "-f",
                "wav",
                "-acodec",
                "pcm_s16le",
                "pipe:1",
            ]
        );
    }

    #[test]
    fn an_unknown_container_is_converted_and_decoded() {
        let (fallback, calls) = fallback(Recorder::replying(wav_bytes()));

        let file = decode_with_fallback(b"junk", Some("m4a"), &fallback).expect("decoded");

        assert_eq!(file.source.format, AudioFormat::Wav);
        assert_eq!(file.source.sample_rate, 48_000);
        assert_eq!(file.source.channels, 2);
        assert_eq!(calls.borrow().len(), 1);
    }

    #[test]
    fn a_known_container_never_reaches_ffmpeg() {
        let (fallback, calls) = fallback(Recorder::default());

        let file = decode_with_fallback(&wav_bytes(), Some("wav"), &fallback).expect("decoded");

        assert_eq!(file.source.format, AudioFormat::Wav);
        assert_eq!(calls.borrow().len(), 0);
    }

    #[test]
    fn a_container_mismatch_never_reaches_ffmpeg() {
        let (fallback, calls) = fallback(Recorder::default());

        let error = decode_with_fallback(b"fLaC\x00\x00\x00\x22", Some("mp3"), &fallback)
            .expect_err("mismatch");

        assert!(
            matches!(error, AudioError::FormatMismatch { magic: "FLAC", .. }),
            "got {error:?}"
        );
        assert_eq!(calls.borrow().len(), 0);
    }

    #[test]
    fn a_failed_conversion_is_reported() {
        let (fallback, _calls) = fallback(Recorder::default());

        let error = decode_with_fallback(b"junk", None, &fallback).expect_err("failed");

        assert!(
            matches!(error, AudioError::FfmpegFailed { ref detail } if detail == "no reply"),
            "got {error:?}"
        );
    }

    #[test]
    fn a_conversion_that_is_not_wave_is_reported() {
        let (fallback, _calls) = fallback(Recorder::replying(b"not a wave file".to_vec()));

        let error = decode_with_fallback(b"junk", None, &fallback).expect_err("not wave");

        assert!(matches!(error, AudioError::NotRiff(_)), "got {error:?}");
    }

    #[test]
    fn a_path_is_read_and_converted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("take.m4a");
        std::fs::write(&path, b"junk").expect("written");
        let (fallback, calls) = fallback(Recorder::replying(wav_bytes()));

        let file = decode_path_with_fallback(&path, &fallback).expect("decoded");

        assert_eq!(file.source.format, AudioFormat::Wav);
        assert_eq!(calls.borrow().len(), 1);
    }

    #[test]
    fn a_missing_binary_names_the_binary_and_the_setting() {
        let fallback = FfmpegFallback::new("/nonexistent/slate-t059-ffmpeg");

        let error = fallback.to_wav(b"input").expect_err("missing");

        assert!(
            matches!(
                error,
                AudioError::FfmpegUnavailable { ref binary, setting, .. }
                    if binary == "/nonexistent/slate-t059-ffmpeg" && setting == FFMPEG_ENV
            ),
            "got {error:?}"
        );
        assert!(error.to_string().contains("SLATE_FFMPEG"), "got {error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_non_zero_exit_is_reported() {
        let fallback = FfmpegFallback::new("/bin/false");

        let error = fallback.to_wav(b"input").expect_err("failed");

        assert!(
            matches!(error, AudioError::FfmpegFailed { ref detail } if detail.contains("exited with")),
            "got {error:?}"
        );
    }

    #[test]
    fn the_environment_names_the_binary() {
        assert_eq!(binary_from(None), PathBuf::from(FFMPEG_BINARY));
        assert_eq!(
            binary_from(Some(OsString::from("/opt/ffmpeg"))),
            PathBuf::from("/opt/ffmpeg")
        );
    }

    #[test]
    fn from_env_follows_the_environment() {
        let expected = binary_from(std::env::var_os(FFMPEG_ENV));

        assert_eq!(FfmpegFallback::from_env().binary(), expected);
    }
}
