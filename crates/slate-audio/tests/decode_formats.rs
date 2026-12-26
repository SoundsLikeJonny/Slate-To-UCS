//! Round-trips the compressed containers a field recorder or an editor produces.
//!
//! The fixtures are 0.25 s of a 440 Hz sine at 48 kHz mono, 16-bit, synthesised for this
//! repository: FLAC and OGG Vorbis are lossless or near-lossless, MP3 and ADTS AAC are lossy
//! and carry encoder delay, so the duration assertions allow one frame of slack. Each case
//! asserts the rate, layout and duration the review table displays, which is what a decode
//! regression would break first.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use slate_audio::{
    decode, decode_path, encode_pcm16, AudioBuffer, AudioError, AudioFormat, TRANSCRIPTION_RATE,
};

const FLAC: &[u8] = include_bytes!("../../../fixtures/audio/slate_sine.flac");
const MP3: &[u8] = include_bytes!("../../../fixtures/audio/slate_sine.mp3");
const OGG: &[u8] = include_bytes!("../../../fixtures/audio/slate_sine.ogg");
const AAC: &[u8] = include_bytes!("../../../fixtures/audio/slate_sine.aac");
const OPUS: &[u8] = include_bytes!("../../../fixtures/audio/slate_opus.ogg");

const FIXTURE_RATE: u32 = 48_000;
const FIXTURE_SECONDS: f64 = 0.25;
const DURATION_SLACK: f64 = 0.05;

fn write_fixture(directory: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, bytes).expect("write fixture");
    path
}

#[test]
fn a_flac_slate_round_trips() {
    let file = decode(FLAC, Some("flac")).expect("decoded");

    assert_eq!(file.source.format, AudioFormat::Flac);
    assert_eq!(file.source.sample_rate, FIXTURE_RATE);
    assert_eq!(file.source.channels, 1);
    assert_eq!(file.source.bits_per_sample, Some(16));
    assert!(
        (file.source.duration_seconds - FIXTURE_SECONDS).abs() < 1e-3,
        "duration {}",
        file.source.duration_seconds
    );
    assert!(file.audio.peak() > 0.3, "peak {}", file.audio.peak());
    assert_eq!(file.bwf, None);
}

#[test]
fn an_mp3_slate_round_trips() {
    let file = decode(MP3, Some("mp3")).expect("decoded");

    assert_eq!(file.source.format, AudioFormat::Mp3);
    assert_eq!(file.source.sample_rate, FIXTURE_RATE);
    assert_eq!(file.source.channels, 1);
    assert!(
        (file.source.duration_seconds - FIXTURE_SECONDS).abs() < DURATION_SLACK,
        "duration {}",
        file.source.duration_seconds
    );
    assert!(file.audio.peak() > 0.3, "peak {}", file.audio.peak());
}

#[test]
fn an_ogg_vorbis_slate_round_trips() {
    let file = decode(OGG, Some("ogg")).expect("decoded");

    assert_eq!(file.source.format, AudioFormat::OggVorbis);
    assert_eq!(file.source.sample_rate, FIXTURE_RATE);
    assert_eq!(file.source.channels, 1);
    assert!(
        (file.source.duration_seconds - FIXTURE_SECONDS).abs() < DURATION_SLACK,
        "duration {}",
        file.source.duration_seconds
    );
    assert!(file.audio.peak() > 0.3, "peak {}", file.audio.peak());
}

#[test]
fn an_adts_aac_slate_round_trips() {
    let file = decode(AAC, Some("aac")).expect("decoded");

    assert_eq!(file.source.format, AudioFormat::Aac);
    assert_eq!(file.source.sample_rate, FIXTURE_RATE);
    assert_eq!(file.source.channels, 1);
    assert!(
        (file.source.duration_seconds - FIXTURE_SECONDS).abs() < DURATION_SLACK,
        "duration {}",
        file.source.duration_seconds
    );
    assert!(file.audio.peak() > 0.3, "peak {}", file.audio.peak());
}

#[test]
fn every_compressed_format_reaches_the_transcription_rate() {
    for (bytes, extension) in [(FLAC, "flac"), (MP3, "mp3"), (OGG, "ogg"), (AAC, "aac")] {
        let file = decode(bytes, Some(extension)).expect("decoded");

        let prepared = file.audio.to_transcription_input().expect("prepared");

        assert_eq!(prepared.channels(), 1, "{extension}");
        assert_eq!(prepared.sample_rate(), TRANSCRIPTION_RATE, "{extension}");
        assert!(
            (prepared.duration_seconds() - FIXTURE_SECONDS).abs() < DURATION_SLACK,
            "{extension} duration {}",
            prepared.duration_seconds()
        );
    }
}

#[test]
fn decode_path_reads_every_format_from_disk() {
    let directory = tempfile::tempdir().expect("temp dir");
    let cases = [
        ("slate.flac", FLAC, AudioFormat::Flac),
        ("slate.mp3", MP3, AudioFormat::Mp3),
        ("slate.ogg", OGG, AudioFormat::OggVorbis),
        ("slate.aac", AAC, AudioFormat::Aac),
    ];

    for (name, bytes, expected) in cases {
        let path = write_fixture(directory.path(), name, bytes);

        let file = decode_path(&path).expect("decoded");

        assert_eq!(file.source.format, expected, "{name}");
        assert_eq!(file.source.sample_rate, FIXTURE_RATE, "{name}");
    }
}

#[test]
fn decode_path_names_a_missing_file() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("absent.flac");

    let error = decode_path(&path).expect_err("missing");

    assert!(
        matches!(&error, AudioError::Io { path: reported, .. } if reported.ends_with("absent.flac")),
        "got {error:?}"
    );
}

#[test]
fn a_wav_slate_round_trips_through_the_dispatch() {
    let buffer = AudioBuffer::new(FIXTURE_RATE, 1, vec![0.25; 4_800]).expect("buffer");
    let bytes = encode_pcm16(&buffer);

    let file = decode(&bytes, Some("wav")).expect("decoded");

    assert_eq!(file.source.format, AudioFormat::Wav);
    assert_eq!(file.source.sample_rate, FIXTURE_RATE);
    assert_eq!(file.source.channels, 1);
    assert_eq!(file.source.bits_per_sample, Some(16));
    assert_eq!(file.audio.frames(), 4_800);
    assert_eq!(file.bwf, None);
}

#[test]
fn a_wav_header_with_a_flac_extension_is_rejected() {
    let buffer = AudioBuffer::new(FIXTURE_RATE, 1, vec![0.0; 16]).expect("buffer");
    let bytes = encode_pcm16(&buffer);

    let error = decode(&bytes, Some("flac")).expect_err("disagreement");

    assert!(
        matches!(
            error,
            AudioError::FormatMismatch {
                magic: "WAVE",
                ref extension
            } if extension == "flac"
        ),
        "got {error:?}"
    );
}

#[test]
fn a_corrupt_flac_stream_is_reported_as_corrupt() {
    let mut bytes = Vec::from(*b"fLaC");
    bytes.extend_from_slice(&[0x00; 64]);

    let error = decode(&bytes, Some("flac")).expect_err("corrupt");

    assert!(
        matches!(
            error,
            AudioError::CorruptStream { format: "FLAC", .. }
                | AudioError::TruncatedStream { format: "FLAC", .. }
        ),
        "got {error:?}"
    );
}

#[test]
fn a_truncated_flac_stream_is_reported_as_truncated() {
    let truncated = &FLAC[..FLAC.len() / 2];

    let error = decode(truncated, Some("flac")).expect_err("truncated");

    assert!(
        matches!(error, AudioError::TruncatedStream { format: "FLAC", .. }),
        "got {error:?}"
    );
}

#[test]
fn an_opus_stream_is_an_unsupported_codec() {
    let error = decode(OPUS, Some("ogg")).expect_err("opus");

    assert!(
        matches!(
            error,
            AudioError::UnsupportedCodec {
                format: "OGG Vorbis",
                ..
            }
        ),
        "got {error:?}"
    );
}

#[test]
fn the_extension_decides_when_the_header_names_nothing() {
    let error = decode(b"not audio at all", Some("flac")).expect_err("garbage");

    assert!(
        matches!(error, AudioError::CorruptStream { format: "FLAC", .. }),
        "got {error:?}"
    );
}

#[test]
fn a_file_with_no_recognisable_container_is_rejected() {
    let error = decode(b"not audio at all", None).expect_err("unknown");

    assert!(
        matches!(error, AudioError::UnknownContainer { .. }),
        "got {error:?}"
    );
}
