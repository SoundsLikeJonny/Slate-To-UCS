//! Channel layouts and the downmix policy the transcription path applies.
//!
//! A field recorder writes four or eight channels as readily as two, and Whisper wants one.
//! The policy is named rather than implied so a review row can say which channels were folded
//! together, and so a take whose channel count the policy does not cover is refused with a
//! message instead of being averaged into something nobody chose.

use std::f32::consts::FRAC_1_SQRT_2;

use crate::buffer::AudioBuffer;
use crate::error::AudioError;

/// `WAVE_FORMAT_EXTENSIBLE` channel-mask bits, in the order the specification lists them.
const MASK_FRONT_LEFT: u32 = 0x0001;
const MASK_FRONT_RIGHT: u32 = 0x0002;
const MASK_FRONT_CENTER: u32 = 0x0004;
const MASK_LOW_FREQUENCY: u32 = 0x0008;
const MASK_BACK_LEFT: u32 = 0x0010;
const MASK_BACK_RIGHT: u32 = 0x0020;
const MASK_SIDE_LEFT: u32 = 0x0200;
const MASK_SIDE_RIGHT: u32 = 0x0400;

/// The channel arrangement a file declares.
///
/// The name is what the review table shows next to the channel count. A count with no
/// standard arrangement is [`ChannelLayout::Other`], which is a reportable state rather than
/// an error: a four-channel take is still decodable when nobody said which four.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelLayout {
    /// One channel.
    Mono,
    /// Front left and front right.
    Stereo,
    /// Front left, front right, back left, back right.
    Quad,
    /// Front left, front right, front centre, low frequency, back left, back right.
    Surround51,
    /// Front left, front right, front centre, low frequency, back left, back right, side left,
    /// side right.
    Surround71,
    /// A channel count with no arrangement this crate names.
    Other(u16),
}

impl ChannelLayout {
    /// The layout a bare channel count implies, when it implies one.
    #[must_use]
    pub fn from_channels(channels: u16) -> Self {
        match channels {
            1 => Self::Mono,
            2 => Self::Stereo,
            4 => Self::Quad,
            6 => Self::Surround51,
            8 => Self::Surround71,
            other => Self::Other(other),
        }
    }

    /// The layout a `WAVE_FORMAT_EXTENSIBLE` channel mask names, or `None` for a mask this
    /// crate does not name.
    ///
    /// A zero mask means the writer did not specify an arrangement, which is not the same as
    /// an arrangement nobody recognises, so it also returns `None`.
    #[must_use]
    pub fn from_mask(mask: u32) -> Option<Self> {
        match mask {
            MASK_FRONT_CENTER => Some(Self::Mono),
            mask if mask == MASK_FRONT_LEFT | MASK_FRONT_RIGHT => Some(Self::Stereo),
            mask if mask
                == MASK_FRONT_LEFT | MASK_FRONT_RIGHT | MASK_BACK_LEFT | MASK_BACK_RIGHT =>
            {
                Some(Self::Quad)
            }
            mask if mask
                == MASK_FRONT_LEFT
                    | MASK_FRONT_RIGHT
                    | MASK_FRONT_CENTER
                    | MASK_LOW_FREQUENCY
                    | MASK_BACK_LEFT
                    | MASK_BACK_RIGHT =>
            {
                Some(Self::Surround51)
            }
            mask if mask
                == MASK_FRONT_LEFT
                    | MASK_FRONT_RIGHT
                    | MASK_FRONT_CENTER
                    | MASK_LOW_FREQUENCY
                    | MASK_BACK_LEFT
                    | MASK_BACK_RIGHT
                    | MASK_SIDE_LEFT
                    | MASK_SIDE_RIGHT =>
            {
                Some(Self::Surround71)
            }
            _ => None,
        }
    }

    /// The channel count the layout carries.
    #[must_use]
    pub fn channels(self) -> u16 {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
            Self::Quad => 4,
            Self::Surround51 => 6,
            Self::Surround71 => 8,
            Self::Other(channels) => channels,
        }
    }

    /// The name the review table and the error messages use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Mono => "mono",
            Self::Stereo => "stereo",
            Self::Quad => "quad",
            Self::Surround51 => "5.1",
            Self::Surround71 => "7.1",
            Self::Other(_) => "unknown",
        }
    }
}

/// How a multichannel take is folded to the mono the transcriber reads.
///
/// [`DownmixPolicy::Average`] covers every channel count with equal weights. The two named
/// surround policies cover one count each and refuse anything else, because averaging a
/// layout the policy does not describe would silently weight a back channel like a front one.
///
/// | policy | channels | weights, in file order | sum |
/// |---|---|---|---|
/// | `Average` | any | `1/n` each | 1 |
/// | `Quad` | 4: FL, FR, BL, BR | 1.0, 1.0, 0.7071, 0.7071 | 3.4142 |
/// | `Surround71` | 8: FL, FR, FC, LFE, BL, BR, SL, SR | 1.0, 1.0, 1.0, 0.0, 0.7071, 0.7071, 0.5, 0.5 | 5.4142 |
///
/// The weighted sum is divided by the sum of the weights, so a signal correlated across every
/// channel stays inside full scale instead of clipping. The low-frequency channel carries no
/// slate content and only adds rumble, so its weight is zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DownmixPolicy {
    /// Equal-weight average of every channel, whatever the count.
    Average,
    /// Quad: front left and right at full weight, back left and right at `-3 dB`.
    Quad,
    /// 7.1: front and centre at full weight, back at `-3 dB`, side at `-6 dB`, LFE dropped.
    Surround71,
}

/// Quad weights in file order: FL, FR, BL, BR.
const QUAD_WEIGHTS: [f32; 4] = [1.0, 1.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2];
/// 7.1 weights in file order: FL, FR, FC, LFE, BL, BR, SL, SR.
const SURROUND_71_WEIGHTS: [f32; 8] = [1.0, 1.0, 1.0, 0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.5, 0.5];

impl DownmixPolicy {
    /// Every policy, in the order the review UI lists them.
    pub const ALL: &'static [Self] = &[Self::Average, Self::Quad, Self::Surround71];

    /// The policy that matches a channel count: [`DownmixPolicy::Quad`] for four,
    /// [`DownmixPolicy::Surround71`] for eight, and [`DownmixPolicy::Average`] for anything
    /// else.
    #[must_use]
    pub fn for_channels(channels: u16) -> Self {
        match channels {
            4 => Self::Quad,
            8 => Self::Surround71,
            _ => Self::Average,
        }
    }

    /// The name the review table and the error messages use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Average => "average",
            Self::Quad => "quad",
            Self::Surround71 => "7.1",
        }
    }

    /// The channel count the policy covers, or `None` when it covers every count.
    #[must_use]
    pub fn channels(self) -> Option<u16> {
        self.weights().map(|weights| weights.len() as u16)
    }

    /// The per-channel weights in file order, or `None` for the equal-weight average.
    #[must_use]
    pub fn weights(self) -> Option<&'static [f32]> {
        match self {
            Self::Average => None,
            Self::Quad => Some(&QUAD_WEIGHTS),
            Self::Surround71 => Some(&SURROUND_71_WEIGHTS),
        }
    }

    /// Fold a buffer to one channel with this policy.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::ChannelCountMismatch`] when the buffer's channel count is not the
    /// one the policy describes. [`DownmixPolicy::Average`] never returns it.
    pub fn downmix(self, buffer: &AudioBuffer) -> Result<AudioBuffer, AudioError> {
        let Some(weights) = self.weights() else {
            return Ok(buffer.downmix());
        };
        let expected = weights.len() as u16;
        if buffer.channels() != expected {
            return Err(AudioError::ChannelCountMismatch {
                policy: self.name(),
                expected,
                channels: buffer.channels(),
            });
        }
        let total: f32 = weights.iter().sum();
        let stride = usize::from(expected);
        let mut mono = Vec::with_capacity(buffer.frames());
        for frame in buffer.samples().chunks_exact(stride) {
            let sum: f32 = frame
                .iter()
                .zip(weights)
                .map(|(sample, weight)| sample * weight)
                .sum();
            mono.push(sum / total);
        }
        AudioBuffer::new(buffer.sample_rate(), 1, mono)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_count_with_a_standard_arrangement_names_it() {
        let cases = [
            (1, ChannelLayout::Mono, "mono"),
            (2, ChannelLayout::Stereo, "stereo"),
            (4, ChannelLayout::Quad, "quad"),
            (6, ChannelLayout::Surround51, "5.1"),
            (8, ChannelLayout::Surround71, "7.1"),
        ];

        for (channels, layout, name) in cases {
            assert_eq!(ChannelLayout::from_channels(channels), layout, "{channels}");
            assert_eq!(layout.name(), name);
            assert_eq!(layout.channels(), channels);
        }
    }

    #[test]
    fn a_count_without_a_standard_arrangement_is_other() {
        let layout = ChannelLayout::from_channels(3);

        assert_eq!(layout, ChannelLayout::Other(3));
        assert_eq!(layout.channels(), 3);
        assert_eq!(layout.name(), "unknown");
    }

    #[test]
    fn a_zero_channel_layout_reports_zero() {
        let layout = ChannelLayout::from_channels(0);

        assert_eq!(layout, ChannelLayout::Other(0));
        assert_eq!(layout.channels(), 0);
    }

    #[test]
    fn every_standard_mask_names_its_layout() {
        let cases = [
            (MASK_FRONT_CENTER, ChannelLayout::Mono),
            (MASK_FRONT_LEFT | MASK_FRONT_RIGHT, ChannelLayout::Stereo),
            (
                MASK_FRONT_LEFT | MASK_FRONT_RIGHT | MASK_BACK_LEFT | MASK_BACK_RIGHT,
                ChannelLayout::Quad,
            ),
            (
                MASK_FRONT_LEFT
                    | MASK_FRONT_RIGHT
                    | MASK_FRONT_CENTER
                    | MASK_LOW_FREQUENCY
                    | MASK_BACK_LEFT
                    | MASK_BACK_RIGHT,
                ChannelLayout::Surround51,
            ),
            (
                MASK_FRONT_LEFT
                    | MASK_FRONT_RIGHT
                    | MASK_FRONT_CENTER
                    | MASK_LOW_FREQUENCY
                    | MASK_BACK_LEFT
                    | MASK_BACK_RIGHT
                    | MASK_SIDE_LEFT
                    | MASK_SIDE_RIGHT,
                ChannelLayout::Surround71,
            ),
        ];

        for (mask, layout) in cases {
            assert_eq!(ChannelLayout::from_mask(mask), Some(layout), "{mask:#x}");
        }
    }

    #[test]
    fn a_zero_or_unrecognised_mask_names_no_layout() {
        assert_eq!(ChannelLayout::from_mask(0), None);
        assert_eq!(ChannelLayout::from_mask(MASK_FRONT_LEFT), None);
        assert_eq!(ChannelLayout::from_mask(0xFFFF_FFFF), None);
    }

    #[test]
    fn every_policy_has_a_distinct_name() {
        let names: Vec<&str> = DownmixPolicy::ALL.iter().map(|p| p.name()).collect();

        assert_eq!(names, vec!["average", "quad", "7.1"]);
    }

    #[test]
    fn a_policy_covers_the_count_it_describes() {
        assert_eq!(DownmixPolicy::Average.channels(), None);
        assert_eq!(DownmixPolicy::Quad.channels(), Some(4));
        assert_eq!(DownmixPolicy::Surround71.channels(), Some(8));
    }

    #[test]
    fn every_weight_table_sums_to_one_after_normalisation() {
        for policy in DownmixPolicy::ALL {
            let Some(weights) = policy.weights() else {
                continue;
            };
            let total: f32 = weights.iter().sum();
            let normalised: f32 = weights.iter().map(|w| w / total).sum();
            assert!(
                (normalised - 1.0).abs() < 1e-6,
                "{} sums to {normalised}",
                policy.name()
            );
        }
    }

    #[test]
    fn the_low_frequency_channel_contributes_nothing() {
        let weights = DownmixPolicy::Surround71.weights().expect("weights");

        assert_eq!(weights[3], 0.0);
    }

    #[test]
    fn four_channels_are_folded_with_the_quad_weights() {
        let buffer = AudioBuffer::new(48_000, 4, vec![1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0])
            .expect("buffer");

        let mono = DownmixPolicy::Quad.downmix(&buffer).expect("downmixed");

        assert_eq!(mono.channels(), 1);
        assert_eq!(mono.sample_rate(), 48_000);
        assert_eq!(mono.frames(), 2);
        assert!((mono.samples()[0] - 1.0).abs() < 1e-6);
        assert_eq!(mono.samples()[1], 0.0);
    }

    #[test]
    fn eight_channels_are_folded_with_the_surround_weights() {
        let mut samples = vec![0.0; 8];
        samples[2] = 1.0;
        let buffer = AudioBuffer::new(48_000, 8, samples).expect("buffer");

        let mono = DownmixPolicy::Surround71
            .downmix(&buffer)
            .expect("downmixed");

        let total: f32 = SURROUND_71_WEIGHTS.iter().sum();
        assert!((mono.samples()[0] - 1.0 / total).abs() < 1e-6);
    }

    #[test]
    fn a_back_channel_weighs_less_than_a_front_one() {
        let front = AudioBuffer::new(48_000, 4, vec![1.0, 0.0, 0.0, 0.0]).expect("buffer");
        let back = AudioBuffer::new(48_000, 4, vec![0.0, 0.0, 1.0, 0.0]).expect("buffer");

        let front = DownmixPolicy::Quad.downmix(&front).expect("front");
        let back = DownmixPolicy::Quad.downmix(&back).expect("back");

        assert!(front.samples()[0] > back.samples()[0]);
    }

    #[test]
    fn the_average_policy_covers_any_channel_count() {
        let buffer = AudioBuffer::new(48_000, 3, vec![0.0, 0.5, 1.0]).expect("buffer");

        let mono = DownmixPolicy::Average.downmix(&buffer).expect("downmixed");

        assert_eq!(mono.samples(), &[0.5]);
    }

    #[test]
    fn a_policy_refuses_a_channel_count_it_does_not_describe() {
        let buffer = AudioBuffer::new(48_000, 6, vec![0.0; 6]).expect("buffer");

        let error = DownmixPolicy::Quad
            .downmix(&buffer)
            .expect_err("six channels");

        assert!(
            matches!(
                error,
                AudioError::ChannelCountMismatch {
                    policy: "quad",
                    expected: 4,
                    channels: 6
                }
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn the_policy_for_a_count_is_the_named_one_where_it_exists() {
        assert_eq!(DownmixPolicy::for_channels(1), DownmixPolicy::Average);
        assert_eq!(DownmixPolicy::for_channels(2), DownmixPolicy::Average);
        assert_eq!(DownmixPolicy::for_channels(4), DownmixPolicy::Quad);
        assert_eq!(DownmixPolicy::for_channels(6), DownmixPolicy::Average);
        assert_eq!(DownmixPolicy::for_channels(8), DownmixPolicy::Surround71);
    }

    #[test]
    fn an_empty_buffer_downmixes_to_no_frames() {
        let buffer = AudioBuffer::new(48_000, 8, vec![]).expect("buffer");

        let mono = DownmixPolicy::Surround71
            .downmix(&buffer)
            .expect("downmixed");

        assert!(mono.is_empty());
    }
}
