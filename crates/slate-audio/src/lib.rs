//! Audio discovery, container decoding, resampling and slate detection for the transcription
//! path.
//!
//! Every file the review queue accepts passes through here before transcription: the folder
//! is walked for audio, the container is decoded, the channels are folded to mono under a
//! named [`DownmixPolicy`], and the result is resampled to the 16 kHz mono that Whisper
//! expects. WAVE, BWF, RF64 and polywav are decoded here; FLAC, MP3, OGG Vorbis and ADTS AAC
//! go through `symphonia` behind [`decode`]. A container none of them reads is refused with a
//! message naming what is supported; the `ffmpeg-sidecar` feature, off by default, adds an
//! optional ffmpeg fallback that is never required. [`segment`] then cuts the take into
//! candidate slates and ranks them, reading frame probabilities from a [`VoiceDetector`].
//!
//! ```
//! use slate_audio::{AudioBuffer, TRANSCRIPTION_RATE};
//!
//! let buffer = AudioBuffer::new(48_000, 2, vec![0.5; 48_000 * 2]).expect("buffer");
//! let prepared = buffer.to_transcription_input().expect("prepared");
//!
//! assert_eq!(prepared.channels(), 1);
//! assert_eq!(prepared.sample_rate(), TRANSCRIPTION_RATE);
//! assert_eq!(prepared.frames(), 16_000);
//! ```

#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod buffer;
mod decode;
mod error;
#[cfg(feature = "ffmpeg-sidecar")]
mod ffmpeg;
mod layout;
mod process;
mod resample;
mod scan;
mod segment;
mod vad;
mod wav;

pub use buffer::AudioBuffer;
pub use decode::{decode, decode_path, detect, AudioFormat, DecodedFile, SourceInfo};
pub use error::AudioError;
#[cfg(feature = "ffmpeg-sidecar")]
pub use ffmpeg::{
    decode_path_with_fallback, decode_with_fallback, CommandRunner, FfmpegFallback, SystemRunner,
    FFMPEG_BINARY, FFMPEG_ENV,
};
pub use layout::{ChannelLayout, DownmixPolicy};
pub use process::Cancellable;
pub use resample::{output_len, resample_channel};
pub use scan::{
    has_audio_magic, scan, ScanOptions, ScanReport, SkipReason, SkippedEntry, UnreadableDirectory,
    AUDIO_EXTENSIONS, DEFAULT_MAX_DEPTH,
};
pub use segment::{segment, RankReason, SegmentOptions, SlateRegion};
#[cfg(feature = "silero")]
pub use vad::{read_model, SileroDetector, SileroSession, SILERO_FRAME_LEN};
pub use vad::{
    EnergyDetector, EnergyThresholds, VoiceDetector, DEFAULT_CEILING_DB, DEFAULT_FLOOR_DB,
    DEFAULT_FRAME_LEN,
};
pub use wav::{
    chunk_list, decode_file, encode_pcm16, parse, read_header, write_pcm16, BwfMetadata, Chunk,
    CuePoint, Ds64Entry, Ds64Info, InfoEntry, IxmlMetadata, SampleLoop, SampleMetadata, TakeInfo,
    WavFile, WavHeader, MAX_DECODE_BYTES, MAX_HEADER_CHUNK_BYTES,
};

/// The rate Whisper models are trained on, and the only rate the transcriber accepts.
pub const TRANSCRIPTION_RATE: u32 = 16_000;
