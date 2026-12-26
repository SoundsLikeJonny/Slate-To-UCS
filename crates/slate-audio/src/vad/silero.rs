//! Silero VAD through an ONNX session the caller supplies.
//!
//! The model is pinned by SHA-256 in `models/manifest.toml` and is never committed. This
//! module does not link an ONNX runtime: the session is a trait object, so the shell or the
//! sidecar decides which runtime to load and this crate keeps its dependency footprint. The
//! feature is off by default, so a build that never enables it carries no model and no
//! runtime.

use std::path::Path;

use crate::error::AudioError;

use super::VoiceDetector;

/// The frame length the Silero v5 model expects at 16 kHz.
pub const SILERO_FRAME_LEN: usize = 512;

/// One inference call into a Silero ONNX session.
///
/// The caller owns the runtime, the model file and the recurrent state the model carries
/// between frames; this trait is the seam that keeps `slate-audio` free of them.
pub trait SileroSession {
    /// The speech probability for one [`SILERO_FRAME_LEN`]-sample frame.
    ///
    /// # Errors
    ///
    /// Returns whatever the runtime reports for a failed inference.
    fn speech_probability(&mut self, frame: &[f32]) -> Result<f32, AudioError>;
}

/// Speech probability from the pinned Silero ONNX model.
pub struct SileroDetector {
    session: Box<dyn SileroSession>,
}

impl SileroDetector {
    /// Wrap a session.
    #[must_use]
    pub fn new(session: Box<dyn SileroSession>) -> Self {
        Self { session }
    }
}

impl VoiceDetector for SileroDetector {
    fn frame_len(&self) -> usize {
        SILERO_FRAME_LEN
    }

    fn name(&self) -> &'static str {
        "silero"
    }

    fn speech_probabilities(&mut self, samples: &[f32]) -> Result<Vec<f32>, AudioError> {
        let mut probabilities = Vec::with_capacity(samples.len().div_ceil(SILERO_FRAME_LEN));
        for chunk in samples.chunks(SILERO_FRAME_LEN) {
            let mut frame = [0.0_f32; SILERO_FRAME_LEN];
            frame[..chunk.len()].copy_from_slice(chunk);
            probabilities.push(self.session.speech_probability(&frame)?.clamp(0.0, 1.0));
        }
        Ok(probabilities)
    }
}

/// Read the pinned model bytes.
///
/// The caller checks the bytes against the SHA-256 in `models/manifest.toml` before handing
/// them to a runtime; this function only reads the file.
///
/// # Errors
///
/// Returns [`AudioError::ModelUnavailable`] when the file cannot be read.
pub fn read_model(path: impl AsRef<Path>) -> Result<Vec<u8>, AudioError> {
    let path = path.as_ref();
    std::fs::read(path).map_err(|_| AudioError::ModelUnavailable {
        path: path.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed {
        probability: f32,
        fail: bool,
        frames: usize,
    }

    impl SileroSession for Fixed {
        fn speech_probability(&mut self, frame: &[f32]) -> Result<f32, AudioError> {
            assert_eq!(frame.len(), SILERO_FRAME_LEN);
            self.frames += 1;
            if self.fail {
                return Err(AudioError::ModelUnavailable {
                    path: "silero_vad.onnx".into(),
                });
            }
            Ok(self.probability)
        }
    }

    fn detector(probability: f32) -> SileroDetector {
        SileroDetector::new(Box::new(Fixed {
            probability,
            fail: false,
            frames: 0,
        }))
    }

    #[test]
    fn the_frame_length_is_the_model_frame() {
        let detector = detector(0.5);

        assert_eq!(detector.frame_len(), SILERO_FRAME_LEN);
        assert_eq!(detector.name(), "silero");
    }

    #[test]
    fn every_frame_is_padded_and_scored() {
        let mut detector = detector(0.75);

        let probabilities = detector
            .speech_probabilities(&[0.1; SILERO_FRAME_LEN + 1])
            .expect("frames");

        assert_eq!(probabilities, vec![0.75, 0.75]);
    }

    #[test]
    fn a_probability_outside_the_unit_range_is_clamped() {
        let mut detector = detector(1.5);

        let probabilities = detector.speech_probabilities(&[0.1; 8]).expect("frames");

        assert_eq!(probabilities, vec![1.0]);
    }

    #[test]
    fn an_empty_take_has_no_frames() {
        let mut detector = detector(0.5);

        let probabilities = detector.speech_probabilities(&[]).expect("frames");

        assert!(probabilities.is_empty());
    }

    #[test]
    fn a_session_failure_is_returned() {
        let mut detector = SileroDetector::new(Box::new(Fixed {
            probability: 0.5,
            fail: true,
            frames: 0,
        }));

        let error = detector
            .speech_probabilities(&[0.1; 8])
            .expect_err("session failed");

        assert!(matches!(error, AudioError::ModelUnavailable { .. }));
    }

    #[test]
    fn a_missing_model_is_reported_with_its_path() {
        let error = read_model("definitely-not-a-model.onnx").expect_err("missing");

        assert!(matches!(error, AudioError::ModelUnavailable { .. }));
        assert!(error.to_string().contains("definitely-not-a-model.onnx"));
    }

    #[test]
    fn a_present_model_is_read_back() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("silero_vad.onnx");
        std::fs::write(&path, b"onnx").expect("write");

        let bytes = read_model(&path).expect("read");

        assert_eq!(bytes, b"onnx");
    }
}
