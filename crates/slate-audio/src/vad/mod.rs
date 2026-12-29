//! Voice activity detection: the frame-level speech probability the segmenter reads.
//!
//! Two detectors implement [`VoiceDetector`]. [`EnergyDetector`] is the default and needs no
//! model file, no runtime and no network, so every offline run and every test reproduces it
//! exactly. The Silero ONNX detector lives behind the `silero` feature, which is off by
//! default: an ONNX runtime is a heavy dependency for a crate whose job is to decode a WAV,
//! and a recordist who never enables it still gets a working slate detector.

mod energy;
#[cfg(feature = "silero")]
mod silero;

pub use energy::{
    EnergyDetector, EnergyThresholds, DEFAULT_CEILING_DB, DEFAULT_FLOOR_DB, DEFAULT_FRAME_LEN,
};
#[cfg(feature = "silero")]
pub use silero::{read_model, SileroDetector, SileroSession, SILERO_FRAME_LEN};

use crate::error::AudioError;

/// A frame-level speech probability source.
///
/// A detector answers one question per frame: how likely is this frame to hold speech. It
/// never decides where a slate starts, which is [`crate::segment`]'s job, so a better model
/// improves every consumer without changing the segmentation rules.
pub trait VoiceDetector {
    /// The number of samples one frame holds.
    ///
    /// A zero length is refused by [`crate::segment`] rather than divided by.
    fn frame_len(&self) -> usize;

    /// The name the review UI and the diagnostics show.
    fn name(&self) -> &'static str;

    /// The speech probability of every frame, in `[0.0, 1.0]`.
    ///
    /// A final partial frame is included, so the returned length is
    /// `samples.len().div_ceil(frame_len())`.
    ///
    /// # Errors
    ///
    /// Returns whatever the underlying model reports; the energy fallback cannot fail.
    fn speech_probabilities(&mut self, samples: &[f32]) -> Result<Vec<f32>, AudioError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed {
        frame_len: usize,
    }

    impl VoiceDetector for Fixed {
        fn frame_len(&self) -> usize {
            self.frame_len
        }

        fn name(&self) -> &'static str {
            "fixed"
        }

        fn speech_probabilities(&mut self, samples: &[f32]) -> Result<Vec<f32>, AudioError> {
            Ok(vec![0.5; samples.len().div_ceil(self.frame_len.max(1))])
        }
    }

    #[test]
    fn a_detector_is_usable_through_the_trait_object() {
        let mut detector = Fixed { frame_len: 4 };
        let detector: &mut dyn VoiceDetector = &mut detector;

        let probabilities = detector.speech_probabilities(&[0.0; 9]).expect("frames");

        assert_eq!(detector.name(), "fixed");
        assert_eq!(detector.frame_len(), 4);
        assert_eq!(probabilities, vec![0.5, 0.5, 0.5]);
    }

    #[test]
    fn the_energy_fallback_is_the_default_detector() {
        let mut detector = EnergyDetector::default();

        assert_eq!(detector.name(), "energy");
        assert_eq!(detector.frame_len(), DEFAULT_FRAME_LEN);
        assert_eq!(
            detector.speech_probabilities(&[0.0; 640]).expect("frames"),
            vec![0.0, 0.0]
        );
    }
}
