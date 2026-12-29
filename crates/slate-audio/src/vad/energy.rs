//! The energy fallback: speech probability from frame loudness alone.
//!
//! It needs no model, no runtime and no network, and its output is a pure function of the
//! samples, so a test and an offline run reproduce it exactly. It is deliberately dull: a
//! frame is speech when its RMS sits above the room floor. That finds a slate spoken into a
//! recorder and is wrong for anything quieter than the noise it sits in, which is why the
//! Silero path exists and why the segmenter ranks rather than decides.

use crate::error::AudioError;

use super::VoiceDetector;

/// The frame length the fallback uses at 16 kHz: 20 ms.
pub const DEFAULT_FRAME_LEN: usize = 320;

/// The RMS at or below which a frame counts as silence, in dBFS.
pub const DEFAULT_FLOOR_DB: f32 = -50.0;

/// The RMS at or above which a frame counts as fully speech, in dBFS.
pub const DEFAULT_CEILING_DB: f32 = -20.0;

/// The level a digitally silent frame is reported at, in dBFS.
const SILENCE_DB: f32 = -140.0;

/// The dBFS window the fallback maps onto a probability.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnergyThresholds {
    floor_db: f32,
    ceiling_db: f32,
}

impl EnergyThresholds {
    /// Build a window, refusing one that does not describe a range.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::BadThresholds`] when `ceiling_db` is not above `floor_db`, which
    /// includes a NaN bound.
    pub fn new(floor_db: f32, ceiling_db: f32) -> Result<Self, AudioError> {
        if ceiling_db.partial_cmp(&floor_db) != Some(std::cmp::Ordering::Greater) {
            return Err(AudioError::BadThresholds {
                floor_db,
                ceiling_db,
            });
        }
        Ok(Self {
            floor_db,
            ceiling_db,
        })
    }

    /// The floor, in dBFS.
    #[must_use]
    pub fn floor_db(&self) -> f32 {
        self.floor_db
    }

    /// The ceiling, in dBFS.
    #[must_use]
    pub fn ceiling_db(&self) -> f32 {
        self.ceiling_db
    }

    /// The probability a frame at `rms_db` carries, clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn probability(&self, rms_db: f32) -> f32 {
        ((rms_db - self.floor_db) / (self.ceiling_db - self.floor_db)).clamp(0.0, 1.0)
    }
}

impl Default for EnergyThresholds {
    fn default() -> Self {
        Self {
            floor_db: DEFAULT_FLOOR_DB,
            ceiling_db: DEFAULT_CEILING_DB,
        }
    }
}

/// Speech probability from frame RMS, with no model and no runtime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnergyDetector {
    frame_len: usize,
    thresholds: EnergyThresholds,
}

impl EnergyDetector {
    /// Build a detector over `frame_len`-sample frames.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::BadFrameLength`] when `frame_len` is zero.
    pub fn new(frame_len: usize) -> Result<Self, AudioError> {
        if frame_len == 0 {
            return Err(AudioError::BadFrameLength);
        }
        Ok(Self {
            frame_len,
            thresholds: EnergyThresholds::default(),
        })
    }

    /// Replace the dBFS window the probability is mapped through.
    #[must_use]
    pub fn with_thresholds(mut self, thresholds: EnergyThresholds) -> Self {
        self.thresholds = thresholds;
        self
    }

    /// The dBFS window in use.
    #[must_use]
    pub fn thresholds(&self) -> EnergyThresholds {
        self.thresholds
    }

    /// The RMS of one frame in dBFS, with digital silence reported as [`SILENCE_DB`].
    #[must_use]
    pub fn frame_db(frame: &[f32]) -> f32 {
        if frame.is_empty() {
            return SILENCE_DB;
        }
        let sum: f32 = frame.iter().map(|sample| sample * sample).sum();
        let rms = (sum / frame.len() as f32).sqrt();
        if rms <= 0.0 {
            return SILENCE_DB;
        }
        (20.0 * rms.log10()).max(SILENCE_DB)
    }
}

impl Default for EnergyDetector {
    fn default() -> Self {
        Self {
            frame_len: DEFAULT_FRAME_LEN,
            thresholds: EnergyThresholds::default(),
        }
    }
}

impl VoiceDetector for EnergyDetector {
    fn frame_len(&self) -> usize {
        self.frame_len
    }

    fn name(&self) -> &'static str {
        "energy"
    }

    fn speech_probabilities(&mut self, samples: &[f32]) -> Result<Vec<f32>, AudioError> {
        Ok(samples
            .chunks(self.frame_len)
            .map(|frame| self.thresholds.probability(Self::frame_db(frame)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detector() -> EnergyDetector {
        EnergyDetector::new(4).expect("detector")
    }

    #[test]
    fn a_zero_frame_length_is_refused() {
        let error = EnergyDetector::new(0).expect_err("zero frame");

        assert!(matches!(error, AudioError::BadFrameLength));
    }

    #[test]
    fn the_default_is_twenty_milliseconds_at_sixteen_kilohertz() {
        let detector = EnergyDetector::default();

        assert_eq!(detector.frame_len(), 320);
        assert_eq!(detector.thresholds(), EnergyThresholds::default());
    }

    #[test]
    fn digital_silence_scores_zero() {
        let mut detector = detector();

        let probabilities = detector.speech_probabilities(&[0.0; 8]).expect("frames");

        assert_eq!(probabilities, vec![0.0, 0.0]);
    }

    #[test]
    fn a_full_scale_square_scores_one() {
        let mut detector = detector();

        let probabilities = detector
            .speech_probabilities(&[1.0, -1.0, 1.0, -1.0])
            .expect("frames");

        assert_eq!(probabilities, vec![1.0]);
    }

    #[test]
    fn the_probability_ramps_between_the_thresholds() {
        let thresholds = EnergyThresholds::default();

        assert_eq!(thresholds.probability(-60.0), 0.0);
        assert_eq!(thresholds.probability(-50.0), 0.0);
        assert!((thresholds.probability(-35.0) - 0.5).abs() < 1e-6);
        assert_eq!(thresholds.probability(-20.0), 1.0);
        assert_eq!(thresholds.probability(0.0), 1.0);
    }

    #[test]
    fn a_partial_final_frame_is_included() {
        let mut detector = detector();

        let probabilities = detector.speech_probabilities(&[0.0; 6]).expect("frames");

        assert_eq!(probabilities.len(), 2);
    }

    #[test]
    fn an_empty_take_has_no_frames() {
        let mut detector = detector();

        let probabilities = detector.speech_probabilities(&[]).expect("frames");

        assert!(probabilities.is_empty());
    }

    #[test]
    fn a_custom_window_moves_the_mapping() {
        let thresholds = EnergyThresholds::new(-80.0, -60.0).expect("thresholds");
        let mut detector = detector().with_thresholds(thresholds);

        let probabilities = detector
            .speech_probabilities(&[0.001, 0.001, 0.001, 0.001])
            .expect("frames");

        assert_eq!(detector.thresholds(), thresholds);
        assert_eq!(probabilities, vec![1.0]);
    }

    #[test]
    fn frame_db_of_silence_is_the_floor() {
        assert_eq!(EnergyDetector::frame_db(&[0.0, 0.0]), SILENCE_DB);
    }

    #[test]
    fn frame_db_of_an_empty_frame_is_the_floor() {
        assert_eq!(EnergyDetector::frame_db(&[]), SILENCE_DB);
    }

    #[test]
    fn frame_db_of_a_half_scale_square_is_minus_six() {
        let db = EnergyDetector::frame_db(&[0.5, -0.5]);

        assert!((db - -6.020_6).abs() < 1e-3, "got {db}");
    }

    #[test]
    fn thresholds_refuse_a_ceiling_below_the_floor() {
        let error = EnergyThresholds::new(-20.0, -50.0).expect_err("inverted");

        assert!(matches!(
            error,
            AudioError::BadThresholds {
                floor_db: -20.0,
                ceiling_db: -50.0
            }
        ));
    }

    #[test]
    fn thresholds_refuse_equal_bounds() {
        let error = EnergyThresholds::new(-30.0, -30.0).expect_err("flat");

        assert!(matches!(error, AudioError::BadThresholds { .. }));
    }

    #[test]
    fn thresholds_refuse_a_nan_bound() {
        let error = EnergyThresholds::new(f32::NAN, -20.0).expect_err("nan");

        assert!(matches!(error, AudioError::BadThresholds { .. }));
    }

    #[test]
    fn thresholds_report_their_window() {
        let thresholds = EnergyThresholds::new(-70.0, -10.0).expect("thresholds");

        assert_eq!(thresholds.floor_db(), -70.0);
        assert_eq!(thresholds.ceiling_db(), -10.0);
    }

    #[test]
    fn the_same_samples_produce_the_same_probabilities() {
        let samples: Vec<f32> = (0..64).map(|i| (i as f32 / 64.0) - 0.5).collect();
        let mut first = detector();
        let mut second = detector();

        let a = first.speech_probabilities(&samples).expect("frames");
        let b = second.speech_probabilities(&samples).expect("frames");

        assert_eq!(a, b);
    }
}
