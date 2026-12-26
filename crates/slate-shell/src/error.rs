//! The error every shell command returns.

use thiserror::Error;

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
}

impl ShellError {
    /// A stable, lower-snake-case identifier for the IPC error shape.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Audio(_) => "audio",
            Self::ProbeUnsupported { .. } => "probe_unsupported",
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
}
