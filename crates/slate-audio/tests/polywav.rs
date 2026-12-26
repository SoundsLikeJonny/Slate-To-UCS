//! Round-trips the polywav fixture: eight channels split across two `data` chunks.
//!
//! The fixture is 8 frames of 8 kHz 16-bit PCM, synthesised for this repository, with a `bext`
//! slate and an iXML take list naming the two four-channel takes. Each case asserts what the
//! review table shows for a multitrack take — channel count, layout name, take names and
//! channel ranges — plus the fold to the mono the transcriber reads.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use slate_audio::{decode, parse, ChannelLayout, DownmixPolicy, TakeInfo, TRANSCRIPTION_RATE};

const POLYWAV: &[u8] = include_bytes!("../../../fixtures/audio/polywav_8ch.wav");

const FIXTURE_RATE: u32 = 8_000;
const FIXTURE_FRAMES: usize = 8;

/// The per-channel value of frame zero, in file order.
const FIRST_FRAME: [f32; 8] = [0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 0.9375];

fn take(index: u16, name: &str, first_channel: u16) -> TakeInfo {
    TakeInfo {
        index,
        name: Some(name.to_string()),
        first_channel,
        channels: 4,
        sample_offset: 0,
        sample_length: FIXTURE_FRAMES as u64,
    }
}

#[test]
fn the_polywav_fixture_reports_two_takes() {
    let file = parse(POLYWAV).expect("decoded");

    assert!(file.is_polywav());
    assert_eq!(file.takes, vec![take(0, "Boom", 0), take(1, "Lav", 4)]);
}

#[test]
fn the_polywav_fixture_interleaves_its_chunks() {
    let file = parse(POLYWAV).expect("decoded");

    assert_eq!(file.audio.channels(), 8);
    assert_eq!(file.audio.frames(), FIXTURE_FRAMES);
    assert_eq!(file.audio.sample_rate(), FIXTURE_RATE);
    assert_eq!(&file.audio.samples()[..8], &FIRST_FRAME);
    assert_eq!(&file.audio.samples()[56..64], &FIRST_FRAME);
}

#[test]
fn the_polywav_fixture_reports_its_layout() {
    let file = parse(POLYWAV).expect("decoded");

    assert_eq!(file.layout, ChannelLayout::Surround71);
    assert_eq!(file.layout.channels(), 8);
    assert_eq!(file.layout.name(), "7.1");
}

#[test]
fn the_polywav_fixture_keeps_its_bext_slate() {
    let file = parse(POLYWAV).expect("decoded");

    let bwf = file.bwf.expect("bext present");
    assert_eq!(bwf.description, "POLYWAV 8CH TAKE 1");
    assert_eq!(bwf.originator, "Slate");
    assert_eq!(bwf.originator_reference, "ROLL01");
}

#[test]
fn the_polywav_fixture_downmixes_with_the_surround_policy() {
    let file = parse(POLYWAV).expect("decoded");

    let mono = DownmixPolicy::Surround71
        .downmix(&file.audio)
        .expect("downmixed");

    let weights = DownmixPolicy::Surround71.weights().expect("weights");
    let total: f32 = weights.iter().sum();
    let expected: f32 = FIRST_FRAME
        .iter()
        .zip(weights)
        .map(|(sample, weight)| sample * weight)
        .sum::<f32>()
        / total;
    assert_eq!(mono.channels(), 1);
    assert_eq!(mono.frames(), FIXTURE_FRAMES);
    assert!(
        (mono.samples()[0] - expected).abs() < 1e-6,
        "{} vs {expected}",
        mono.samples()[0]
    );
}

#[test]
fn the_polywav_fixture_reaches_the_transcription_rate() {
    let file = parse(POLYWAV).expect("decoded");

    let prepared = file.audio.to_transcription_input().expect("prepared");

    assert_eq!(prepared.channels(), 1);
    assert_eq!(prepared.sample_rate(), TRANSCRIPTION_RATE);
    assert_eq!(prepared.frames(), FIXTURE_FRAMES * 2);
}

#[test]
fn the_dispatch_reports_the_polywav_takes_and_layout() {
    let file = decode(POLYWAV, Some("wav")).expect("decoded");

    assert_eq!(file.source.channels, 8);
    assert_eq!(file.source.layout, ChannelLayout::Surround71);
    assert_eq!(file.source.bits_per_sample, Some(16));
    assert_eq!(file.takes.len(), 2);
    assert_eq!(file.takes[1].name.as_deref(), Some("Lav"));
}
