//! The error every shell command returns.

use thiserror::Error;

use crate::transcribe::TranscribeError;

/// Everything a shell command can fail with.
///
/// The Tauri crate will map this to the `CommandError` shape the front end receives, so the
/// variant set is the contract's error vocabulary rather than an internal detail.
#[derive(Debug, Error)]
pub enum ShellError {
    /// The audio layer refused a file or a folder.
    #[error(transparent)]
    Audio(#[from] slate_audio::AudioError),

    /// The container's header does not carry the stream parameters a probe reports.
    #[error("a {format} header does not carry the sample rate and channel count")]
    ProbeUnsupported {
        /// The container the header named.
        format: &'static str,
    },

    /// The engine refused the request or could not answer it.
    #[error(transparent)]
    Engine(#[from] slate_engine::EngineError),

    /// Whisper could not run, or its output could not be read.
    #[error(transparent)]
    Transcribe(#[from] TranscribeError),

    /// The tagger refused a plan, a rename or a journal.
    #[error(transparent)]
    Tagger(#[from] slate_tagger::TaggerError),

    /// An export could not be written.
    #[error("{path}: {reason}")]
    Export {
        /// The path involved.
        path: String,
        /// What went wrong.
        reason: String,
    },

    /// The request is not valid.
    #[error("{0}")]
    Invalid(String),
}

impl ShellError {
    /// A stable, lower-snake-case identifier for the IPC error shape.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Audio(_) => "audio",
            Self::ProbeUnsupported { .. } => "probe_unsupported",
            Self::Engine(error) => error.kind(),
            Self::Transcribe(TranscribeError::Cancelled) => "cancelled",
            Self::Transcribe(_) => "transcribe",
            Self::Tagger(_) => "rename",
            Self::Export { .. } => "export",
            Self::Invalid(_) => "bad_request",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_audio_error_reports_the_audio_kind() {
        let error = ShellError::Audio(slate_audio::AudioError::NotADirectory {
            path: "/slates".to_string(),
        });

        assert_eq!(error.kind(), "audio");
    }

    #[test]
    fn the_message_is_the_audio_layers_own() {
        let error = ShellError::Audio(slate_audio::AudioError::NotADirectory {
            path: "/slates".to_string(),
        });

        assert!(error.to_string().contains("/slates"), "got {error}");
    }

    #[test]
    fn an_unsupported_probe_reports_its_own_kind() {
        let error = ShellError::ProbeUnsupported { format: "FLAC" };

        assert_eq!(error.kind(), "probe_unsupported");
        assert_eq!(
            error.to_string(),
            "a FLAC header does not carry the sample rate and channel count"
        );
    }

    #[test]
    fn an_engine_error_keeps_the_engines_kind() {
        let error = ShellError::Engine(slate_engine::EngineError::Unauthorised);

        assert_eq!(error.kind(), "unauthorised");
    }

    #[test]
    fn an_engine_error_message_is_the_engines_own() {
        let error = ShellError::Engine(slate_engine::EngineError::WarmTimeout(60));

        assert_eq!(
            error.to_string(),
            "ttucs serve did not become warm within 60 seconds"
        );
    }

    #[test]
    fn a_cancelled_transcription_reports_its_own_kind() {
        let error = ShellError::Transcribe(TranscribeError::Cancelled);

        assert_eq!(error.kind(), "cancelled");
        assert_eq!(error.to_string(), "transcription cancelled");
    }
}
