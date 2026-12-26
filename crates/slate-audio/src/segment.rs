//! Cutting a take into candidate slates and ranking them.
//!
//! A recordist announces a take at the head or at the tail, so position is the strongest
//! signal a slate has. Duration and speech density separate a spoken slate from a door slam
//! that happened to be loud. The result is ranked rather than chosen: the review UI shows the
//! best region and the alternatives, because a wrong pick has to be visible and editable.

use crate::error::AudioError;
use crate::vad::VoiceDetector;

/// How much of the score the region's position in the take carries.
const POSITION_WEIGHT: f32 = 0.5;

/// How much of the score the region's duration carries.
const DURATION_WEIGHT: f32 = 0.25;

/// How much of the score the region's speech density carries.
const DENSITY_WEIGHT: f32 = 0.25;

/// The position score a region in the middle of the take gets.
const INTERIOR_POSITION: f32 = 0.2;

/// The position score a region at the very end of the take gets, below the head's `1.0`.
const TAIL_POSITION: f32 = 0.8;

/// How far the position score falls across the head or tail window.
const POSITION_FALLOFF: f32 = 0.5;

/// Why a region ranked where it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RankReason {
    /// Speech at the head of the take, where a slate is most often spoken.
    Head,
    /// Speech at the tail of the take.
    Tail,
    /// Speech in the middle of the take.
    Interior,
}

impl RankReason {
    /// The name the review UI shows.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Tail => "tail",
            Self::Interior => "interior",
        }
    }
}

/// One candidate slate: a span of samples, its score, and why it scored that way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlateRegion {
    start: usize,
    end: usize,
    score: f32,
    density: f32,
    reason: RankReason,
}

impl SlateRegion {
    /// The first sample of the region.
    #[must_use]
    pub fn start(&self) -> usize {
        self.start
    }

    /// One past the last sample of the region.
    #[must_use]
    pub fn end(&self) -> usize {
        self.end
    }

    /// The number of samples the region spans.
    #[must_use]
    pub fn samples(&self) -> usize {
        self.end - self.start
    }

    /// The score in `[0.0, 1.0]`; higher is a better slate.
    #[must_use]
    pub fn score(&self) -> f32 {
        self.score
    }

    /// The mean speech probability across the region.
    #[must_use]
    pub fn density(&self) -> f32 {
        self.density
    }

    /// Why the region ranked where it did.
    #[must_use]
    pub fn reason(&self) -> RankReason {
        self.reason
    }

    /// The region's start in seconds at `sample_rate`, or `0.0` for a zero rate.
    #[must_use]
    pub fn start_seconds(&self, sample_rate: u32) -> f64 {
        if sample_rate == 0 {
            return 0.0;
        }
        self.start as f64 / f64::from(sample_rate)
    }

    /// The region's length in seconds at `sample_rate`, or `0.0` for a zero rate.
    #[must_use]
    pub fn duration_seconds(&self, sample_rate: u32) -> f64 {
        if sample_rate == 0 {
            return 0.0;
        }
        self.samples() as f64 / f64::from(sample_rate)
    }
}

/// How a take is cut into candidate slates.
///
/// Every window is a frame count, so the same options describe a take at any sample rate once
/// the detector's frame length is known. The defaults are tuned for 20 ms frames at 16 kHz.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentOptions {
    threshold: f32,
    min_speech_frames: usize,
    max_gap_frames: usize,
    pad_frames: usize,
    head_window_frames: usize,
    tail_window_frames: usize,
    min_duration_frames: usize,
    max_duration_frames: usize,
}

impl Default for SegmentOptions {
    fn default() -> Self {
        Self {
            threshold: 0.5,
            min_speech_frames: 10,
            max_gap_frames: 15,
            pad_frames: 5,
            head_window_frames: 50,
            tail_window_frames: 50,
            min_duration_frames: 15,
            max_duration_frames: 400,
        }
    }
}

impl SegmentOptions {
    /// The defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the probability a frame needs to count as speech, clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn with_threshold(mut self, threshold: f32) -> Self {
        self.threshold = threshold.clamp(0.0, 1.0);
        self
    }

    /// Set the shortest run of speech frames that survives as a region.
    #[must_use]
    pub fn with_min_speech_frames(mut self, frames: usize) -> Self {
        self.min_speech_frames = frames;
        self
    }

    /// Set the longest silence inside a region that does not split it.
    #[must_use]
    pub fn with_max_gap_frames(mut self, frames: usize) -> Self {
        self.max_gap_frames = frames;
        self
    }

    /// Set how far a region is widened on each side, clamped to the take.
    #[must_use]
    pub fn with_pad_frames(mut self, frames: usize) -> Self {
        self.pad_frames = frames;
        self
    }

    /// Set how far into the take still counts as the head.
    #[must_use]
    pub fn with_head_window_frames(mut self, frames: usize) -> Self {
        self.head_window_frames = frames;
        self
    }

    /// Set how far from the end of the take still counts as the tail.
    #[must_use]
    pub fn with_tail_window_frames(mut self, frames: usize) -> Self {
        self.tail_window_frames = frames;
        self
    }

    /// Set the duration band that scores full marks, ordering the two bounds.
    #[must_use]
    pub fn with_duration_range(mut self, min_frames: usize, max_frames: usize) -> Self {
        self.min_duration_frames = min_frames.min(max_frames);
        self.max_duration_frames = min_frames.max(max_frames);
        self
    }

    /// The position score of a region and the reason it carries.
    fn position_score(&self, start: usize, end: usize, total: usize) -> (f32, RankReason) {
        let head = if start <= self.head_window_frames {
            1.0 - POSITION_FALLOFF * ratio(start, self.head_window_frames)
        } else {
            0.0
        };
        let tail_edge = total.saturating_sub(self.tail_window_frames);
        let tail = if end >= tail_edge {
            TAIL_POSITION * (1.0 - POSITION_FALLOFF * ratio(total - end, self.tail_window_frames))
        } else {
            0.0
        };
        if head > 0.0 && head >= tail {
            (head, RankReason::Head)
        } else if tail > 0.0 {
            (tail, RankReason::Tail)
        } else {
            (INTERIOR_POSITION, RankReason::Interior)
        }
    }

    /// The duration score of a region of `frames` frames.
    fn duration_score(&self, frames: usize) -> f32 {
        if frames >= self.min_duration_frames && frames <= self.max_duration_frames {
            1.0
        } else if frames < self.min_duration_frames {
            ratio(frames, self.min_duration_frames)
        } else {
            1.0 - ratio(frames - self.max_duration_frames, self.max_duration_frames)
        }
    }
}

/// `offset / window` clamped to `[0.0, 1.0]`, with a zero window scoring zero.
fn ratio(offset: usize, window: usize) -> f32 {
    if window == 0 {
        return 0.0;
    }
    (offset as f32 / window as f32).min(1.0)
}

/// Cut `samples` into candidate slates, best first.
///
/// The regions are ranked by score, and a tie breaks on the earlier region so the order is
/// stable across runs.
///
/// # Errors
///
/// Returns [`AudioError::BadFrameLength`] when the detector reports a zero frame length, and
/// whatever the detector returns for a failed frame.
pub fn segment(
    detector: &mut dyn VoiceDetector,
    samples: &[f32],
    options: &SegmentOptions,
) -> Result<Vec<SlateRegion>, AudioError> {
    let frame_len = detector.frame_len();
    if frame_len == 0 {
        return Err(AudioError::BadFrameLength);
    }
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    let probabilities = detector.speech_probabilities(samples)?;
    Ok(rank_regions(
        &probabilities,
        frame_len,
        samples.len(),
        options,
    ))
}

/// Score the runs of speech in `probabilities` and rank them.
fn rank_regions(
    probabilities: &[f32],
    frame_len: usize,
    sample_count: usize,
    options: &SegmentOptions,
) -> Vec<SlateRegion> {
    let runs = speech_runs(probabilities, options.threshold);
    let merged = merge_runs(&runs, options.max_gap_frames);
    let padded: Vec<(usize, usize)> = merged
        .into_iter()
        .filter(|(start, end)| end - start >= options.min_speech_frames)
        .map(|(start, end)| {
            (
                start.saturating_sub(options.pad_frames),
                (end + options.pad_frames).min(probabilities.len()),
            )
        })
        .collect();
    let mut regions: Vec<SlateRegion> = merge_runs(&padded, 0)
        .into_iter()
        .map(|(start, end)| {
            let density = mean_density(probabilities, start, end);
            let (position, reason) = options.position_score(start, end, probabilities.len());
            let duration = options.duration_score(end - start);
            SlateRegion {
                start: start * frame_len,
                end: (end * frame_len).min(sample_count),
                score: POSITION_WEIGHT * position
                    + DURATION_WEIGHT * duration
                    + DENSITY_WEIGHT * density,
                density,
                reason,
            }
        })
        .collect();
    regions.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.start.cmp(&b.start)));
    regions
}

/// The frame ranges whose probability reaches `threshold`, end exclusive.
fn speech_runs(probabilities: &[f32], threshold: f32) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut current: Option<(usize, usize)> = None;
    for (index, probability) in probabilities.iter().enumerate() {
        if *probability >= threshold {
            current = Some(match current {
                Some((start, _)) => (start, index + 1),
                None => (index, index + 1),
            });
        } else if let Some(run) = current.take() {
            runs.push(run);
        }
    }
    if let Some(run) = current {
        runs.push(run);
    }
    runs
}

/// Join runs separated by at most `max_gap` frames.
fn merge_runs(runs: &[(usize, usize)], max_gap: usize) -> Vec<(usize, usize)> {
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(runs.len());
    for &(start, end) in runs {
        match merged.last_mut() {
            Some(last) if start.saturating_sub(last.1) <= max_gap => last.1 = end,
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// The mean probability across a frame range.
fn mean_density(probabilities: &[f32], start: usize, end: usize) -> f32 {
    if end <= start {
        return 0.0;
    }
    let sum: f32 = probabilities[start..end].iter().sum();
    sum / (end - start) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed {
        frame_len: usize,
        probabilities: Vec<f32>,
    }

    impl VoiceDetector for Fixed {
        fn frame_len(&self) -> usize {
            self.frame_len
        }

        fn name(&self) -> &'static str {
            "fixed"
        }

        fn speech_probabilities(&mut self, _samples: &[f32]) -> Result<Vec<f32>, AudioError> {
            Ok(self.probabilities.clone())
        }
    }

    struct Failing;

    impl VoiceDetector for Failing {
        fn frame_len(&self) -> usize {
            4
        }

        fn name(&self) -> &'static str {
            "failing"
        }

        fn speech_probabilities(&mut self, _samples: &[f32]) -> Result<Vec<f32>, AudioError> {
            Err(AudioError::BadFrameLength)
        }
    }

    fn detector(probabilities: Vec<f32>) -> Fixed {
        Fixed {
            frame_len: 4,
            probabilities,
        }
    }

    fn run(probabilities: &[f32], options: &SegmentOptions) -> Vec<SlateRegion> {
        let samples = vec![0.0; probabilities.len() * 4];
        segment(&mut detector(probabilities.to_vec()), &samples, options).expect("segmented")
    }

    #[test]
    fn an_empty_take_has_no_regions() {
        let regions = segment(&mut detector(vec![]), &[], &SegmentOptions::new()).expect("empty");

        assert!(regions.is_empty());
    }

    #[test]
    fn a_zero_frame_length_is_refused() {
        let mut detector = Fixed {
            frame_len: 0,
            probabilities: vec![1.0],
        };

        let error = segment(&mut detector, &[0.0; 4], &SegmentOptions::new()).expect_err("zero");

        assert!(matches!(error, AudioError::BadFrameLength));
    }

    #[test]
    fn a_detector_failure_is_returned() {
        let error = segment(&mut Failing, &[0.0; 4], &SegmentOptions::new()).expect_err("failed");

        assert!(matches!(error, AudioError::BadFrameLength));
    }

    #[test]
    fn speech_at_the_head_outranks_speech_in_the_middle() {
        let mut probabilities = vec![0.0; 200];
        probabilities[0..20].fill(0.9);
        probabilities[100..120].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].reason(), RankReason::Head);
        assert_eq!(regions[1].reason(), RankReason::Interior);
        assert!(regions[0].score() > regions[1].score());
    }

    #[test]
    fn speech_at_the_tail_outranks_speech_in_the_middle() {
        let mut probabilities = vec![0.0; 200];
        probabilities[100..120].fill(0.9);
        probabilities[180..200].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert_eq!(regions[0].reason(), RankReason::Tail);
        assert_eq!(regions[1].reason(), RankReason::Interior);
        assert!(regions[0].score() > regions[1].score());
    }

    #[test]
    fn a_head_region_outranks_a_tail_region() {
        let mut probabilities = vec![0.0; 200];
        probabilities[0..20].fill(0.9);
        probabilities[180..200].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert_eq!(regions[0].reason(), RankReason::Head);
        assert_eq!(regions[1].reason(), RankReason::Tail);
        assert!(regions[0].score() > regions[1].score());
    }

    #[test]
    fn a_gap_shorter_than_the_merge_window_is_one_region() {
        let mut probabilities = vec![0.0; 60];
        probabilities[10..20].fill(0.9);
        probabilities[25..35].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert_eq!(regions.len(), 1);
    }

    #[test]
    fn a_gap_longer_than_the_merge_window_is_two_regions() {
        let mut probabilities = vec![0.0; 80];
        probabilities[10..20].fill(0.9);
        probabilities[50..60].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert_eq!(regions.len(), 2);
    }

    #[test]
    fn a_run_shorter_than_the_minimum_is_dropped() {
        let mut probabilities = vec![0.0; 60];
        probabilities[10..12].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert!(regions.is_empty());
    }

    #[test]
    fn padding_is_clamped_to_the_take() {
        let mut probabilities = vec![0.0; 40];
        probabilities[0..20].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert_eq!(regions[0].start(), 0);
        assert_eq!(regions[0].end(), 25 * 4);
    }

    #[test]
    fn overlapping_padded_regions_are_merged() {
        let mut probabilities = vec![0.0; 80];
        probabilities[10..20].fill(0.9);
        probabilities[26..36].fill(0.9);
        let options = SegmentOptions::new()
            .with_max_gap_frames(0)
            .with_pad_frames(5);

        let regions = run(&probabilities, &options);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].start(), 5 * 4);
        assert_eq!(regions[0].end(), 41 * 4);
    }

    #[test]
    fn the_threshold_setter_changes_what_counts_as_speech() {
        let probabilities = vec![0.4; 40];
        let low = SegmentOptions::new().with_threshold(0.3);
        let high = SegmentOptions::new().with_threshold(0.6);

        assert_eq!(run(&probabilities, &low).len(), 1);
        assert!(run(&probabilities, &high).is_empty());
    }

    #[test]
    fn the_threshold_setter_is_clamped_to_the_unit_range() {
        let probabilities = vec![1.0; 40];
        let options = SegmentOptions::new().with_threshold(4.0);

        assert_eq!(run(&probabilities, &options).len(), 1);
    }

    #[test]
    fn the_min_speech_setter_drops_shorter_runs() {
        let mut probabilities = vec![0.0; 60];
        probabilities[10..20].fill(0.9);
        let options = SegmentOptions::new().with_min_speech_frames(20);

        assert!(run(&probabilities, &options).is_empty());
    }

    #[test]
    fn the_max_gap_setter_splits_a_gap() {
        let mut probabilities = vec![0.0; 80];
        probabilities[10..20].fill(0.9);
        probabilities[25..35].fill(0.9);
        let options = SegmentOptions::new()
            .with_max_gap_frames(0)
            .with_pad_frames(0);

        assert_eq!(run(&probabilities, &options).len(), 2);
    }

    #[test]
    fn the_pad_setter_widens_the_region() {
        let mut probabilities = vec![0.0; 80];
        probabilities[30..50].fill(0.9);
        let options = SegmentOptions::new().with_pad_frames(10);

        let regions = run(&probabilities, &options);

        assert_eq!(regions[0].start(), 20 * 4);
        assert_eq!(regions[0].end(), 60 * 4);
    }

    #[test]
    fn the_head_window_setter_moves_the_head_boundary() {
        let mut probabilities = vec![0.0; 200];
        probabilities[60..80].fill(0.9);
        let wide = SegmentOptions::new().with_head_window_frames(100);
        let narrow = SegmentOptions::new().with_head_window_frames(10);

        assert_eq!(run(&probabilities, &wide)[0].reason(), RankReason::Head);
        assert_eq!(
            run(&probabilities, &narrow)[0].reason(),
            RankReason::Interior
        );
    }

    #[test]
    fn the_tail_window_setter_moves_the_tail_boundary() {
        let mut probabilities = vec![0.0; 200];
        probabilities[120..140].fill(0.9);
        let wide = SegmentOptions::new().with_tail_window_frames(100);
        let narrow = SegmentOptions::new().with_tail_window_frames(10);

        assert_eq!(run(&probabilities, &wide)[0].reason(), RankReason::Tail);
        assert_eq!(
            run(&probabilities, &narrow)[0].reason(),
            RankReason::Interior
        );
    }

    #[test]
    fn the_duration_range_setter_orders_its_bounds() {
        let options = SegmentOptions::new().with_duration_range(400, 15);

        assert_eq!(options.min_duration_frames, 15);
        assert_eq!(options.max_duration_frames, 400);
    }

    #[test]
    fn a_region_inside_the_duration_range_scores_full_marks() {
        let options = SegmentOptions::new();

        assert_eq!(options.duration_score(15), 1.0);
        assert_eq!(options.duration_score(400), 1.0);
        assert!(options.duration_score(7) < 1.0);
        assert!(options.duration_score(600) < 1.0);
    }

    #[test]
    fn a_very_long_region_scores_below_a_region_inside_the_range() {
        let mut probabilities = vec![0.0; 900];
        probabilities[0..20].fill(0.9);
        probabilities[100..800].fill(0.9);
        let options = SegmentOptions::new().with_pad_frames(0);

        let regions = run(&probabilities, &options);

        assert_eq!(regions[0].reason(), RankReason::Head);
        assert!(regions[0].score() > regions[1].score());
    }

    #[test]
    fn density_is_the_mean_probability() {
        let mut probabilities = vec![0.0; 40];
        probabilities[10..20].fill(0.8);
        let options = SegmentOptions::new().with_pad_frames(0);

        let regions = run(&probabilities, &options);

        assert!((regions[0].density() - 0.8).abs() < 1e-6);
    }

    #[test]
    fn ties_break_on_the_earlier_region() {
        let mut probabilities = vec![0.0; 200];
        probabilities[80..100].fill(0.9);
        probabilities[120..140].fill(0.9);

        let regions = run(&probabilities, &SegmentOptions::new());

        assert_eq!(regions[0].score(), regions[1].score());
        assert!(regions[0].start() < regions[1].start());
    }

    #[test]
    fn region_accessors_report_samples_and_seconds() {
        let mut probabilities = vec![0.0; 200];
        probabilities[0..20].fill(0.9);
        let options = SegmentOptions::new().with_pad_frames(0);

        let region = run(&probabilities, &options)[0];

        assert_eq!(region.start(), 0);
        assert_eq!(region.end(), 80);
        assert_eq!(region.samples(), 80);
        assert_eq!(region.start_seconds(16_000), 0.0);
        assert!((region.duration_seconds(16_000) - 0.005).abs() < 1e-12);
    }

    #[test]
    fn a_zero_sample_rate_reports_zero_seconds() {
        let mut probabilities = vec![0.0; 40];
        probabilities[0..20].fill(0.9);

        let region = run(&probabilities, &SegmentOptions::new())[0];

        assert_eq!(region.start_seconds(0), 0.0);
        assert_eq!(region.duration_seconds(0), 0.0);
    }

    #[test]
    fn rank_reason_names_are_stable() {
        assert_eq!(RankReason::Head.name(), "head");
        assert_eq!(RankReason::Tail.name(), "tail");
        assert_eq!(RankReason::Interior.name(), "interior");
    }

    #[test]
    fn the_default_options_are_the_new_options() {
        assert_eq!(SegmentOptions::new(), SegmentOptions::default());
    }

    #[test]
    fn an_empty_frame_range_has_no_density() {
        assert_eq!(mean_density(&[0.5, 0.5], 1, 1), 0.0);
    }

    #[test]
    fn a_zero_window_scores_zero_rather_than_dividing() {
        assert_eq!(ratio(4, 0), 0.0);
        assert_eq!(ratio(4, 2), 1.0);
    }
}
