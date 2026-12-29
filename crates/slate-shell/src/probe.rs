//! Header-only audio probing for the review queue.
//!
//! A probe describes a take from its container header, so a 40 GB recording costs the same as
//! a one-second one. Only the WAVE family carries its stream parameters in the header; the
//! other containers are refused with a typed error rather than decoded.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;
use slate_audio::{detect, read_header, AudioError, AudioFormat, ChannelLayout, Chunk};

use crate::ShellError;

/// The header bytes a probe reads before it decides the container.
///
/// The window holds the RIFF header, the `fmt ` chunk and the `data` chunk header of a
/// recorder's file, so a take past this size is described without its payload. A `fmt `
/// chunk that starts past the window is read from the file by offset, not from this prefix.
pub const PROBE_HEADER_BYTES: usize = 64 * 1024;

/// The stream parameters a probe reports.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProbeSource {
    /// The container, as the review table names it.
    pub format: &'static str,
    /// The sample rate in hertz.
    pub sample_rate: u32,
    /// The channel count.
    pub channels: u16,
    /// The channel arrangement, named where the container declares one.
    pub layout: &'static str,
    /// The container width in bits, when the header declares one.
    pub bits_per_sample: Option<u32>,
    /// The duration in seconds, measured from the data chunk's declared length.
    ///
    /// `None` when the `fmt ` chunk declares a zero byte rate, because a duration cannot be
    /// derived from it and zero would be indistinguishable from an empty take.
    pub duration_seconds: Option<f64>,
}

/// What a header probe found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProbeReply {
    /// The file that was probed, serialised as its lossy text.
    #[serde(serialize_with = "crate::scan::serialize_path")]
    pub path: PathBuf,
    /// The container, rate, layout and duration.
    pub source: ProbeSource,
}

/// Describe an audio file from its container header.
///
/// The file is opened three times: once for the first [`PROBE_HEADER_BYTES`] that decide the
/// container, once by [`slate_audio::read_header`] to walk the chunk table, and once to read
/// the `fmt ` body by offset. The walk reads each metadata chunk before `data`, up to
/// [`slate_audio::MAX_HEADER_CHUNK_BYTES`] each. The audio payload is never read, so a large
/// take costs the same as a small one.
///
/// # Errors
///
/// Returns [`ShellError::ProbeUnsupported`] for a container whose header does not carry the
/// stream parameters, and [`ShellError::Audio`] for a file that cannot be read or whose header
/// is malformed.
pub fn probe_file(path: impl AsRef<Path>) -> Result<ProbeReply, ShellError> {
    let path = path.as_ref();
    let header = read_prefix(path)?;
    let extension = path.extension().and_then(OsStr::to_str);
    let format = detect(&header, extension)?;
    let source = match format {
        AudioFormat::Wav => probe_wave(path)?,
        other => {
            return Err(ShellError::ProbeUnsupported {
                format: other.as_str(),
            })
        }
    };
    Ok(ProbeReply {
        path: path.to_path_buf(),
        source,
    })
}

/// Read the first [`PROBE_HEADER_BYTES`] of a file, or the whole file when it is shorter.
fn read_prefix(path: &Path) -> Result<Vec<u8>, AudioError> {
    let file = File::open(path).map_err(|source| io_error(path, source))?;
    let mut header = Vec::with_capacity(PROBE_HEADER_BYTES);
    file.take(PROBE_HEADER_BYTES as u64)
        .read_to_end(&mut header)
        .map_err(|source| io_error(path, source))?;
    Ok(header)
}

/// The error shape the audio layer uses for a file it could not read.
fn io_error(path: &Path, source: std::io::Error) -> AudioError {
    AudioError::Io {
        path: path.display().to_string(),
        source,
    }
}

/// Describe a WAVE, BWF or RF64 file from its chunk table and its `fmt ` chunk.
fn probe_wave(path: &Path) -> Result<ProbeSource, AudioError> {
    let walk = read_header(path)?;
    let fmt = walk
        .chunks
        .iter()
        .find(|chunk| &chunk.id == b"fmt ")
        .ok_or(AudioError::MissingChunk("fmt "))?;
    let body = read_fmt_body(path, fmt)?;
    if body.len() < 16 {
        return Err(AudioError::Truncated {
            chunk: "fmt ",
            claimed: 16,
            available: body.len() as u64,
        });
    }
    let channels = u16::from_le_bytes([body[2], body[3]]);
    let sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
    let byte_rate = u32::from_le_bytes([body[8], body[9], body[10], body[11]]);
    let bits = u16::from_le_bytes([body[14], body[15]]);
    if channels == 0 {
        return Err(AudioError::NoChannels);
    }
    if sample_rate == 0 {
        return Err(AudioError::NoSampleRate);
    }
    let data_len = walk
        .data_len
        .min(walk.file_len.saturating_sub(walk.data_offset));
    Ok(ProbeSource {
        format: AudioFormat::Wav.as_str(),
        sample_rate,
        channels,
        layout: layout_of(&body, channels).name(),
        bits_per_sample: (bits > 0).then_some(u32::from(bits)),
        duration_seconds: (byte_rate != 0).then(|| data_len as f64 / f64::from(byte_rate)),
    })
}

/// Read the `fmt ` payload from the file by offset.
///
/// The probe prefix stops at [`PROBE_HEADER_BYTES`], so a `fmt ` chunk past that window has no
/// bytes in it. The chunk table already located the payload, so the body is read from the file
/// rather than reported as truncated.
fn read_fmt_body(path: &Path, chunk: &Chunk) -> Result<Vec<u8>, AudioError> {
    let mut file = File::open(path).map_err(|source| io_error(path, source))?;
    file.seek(SeekFrom::Start(chunk.offset as u64))
        .map_err(|source| io_error(path, source))?;
    let mut body = Vec::with_capacity(chunk.len);
    file.take(chunk.len as u64)
        .read_to_end(&mut body)
        .map_err(|source| io_error(path, source))?;
    // A time-of-check to time-of-use guard: `read_header` stored the payload length the chunk
    // header declares, so this branch holds only when the file shrank between the two opens.
    if body.len() < chunk.len {
        return Err(AudioError::Truncated {
            chunk: "fmt ",
            claimed: chunk.len as u64,
            available: body.len() as u64,
        });
    }
    Ok(body)
}

/// The layout a `fmt ` body declares, falling back to the bare channel count.
fn layout_of(body: &[u8], channels: u16) -> ChannelLayout {
    let tag = u16::from_le_bytes([body[0], body[1]]);
    if tag == 0xFFFE && body.len() >= 24 {
        let mask = u32::from_le_bytes([body[20], body[21], body[22], body[23]]);
        if let Some(layout) = ChannelLayout::from_mask(mask) {
            return layout;
        }
    }
    ChannelLayout::from_channels(channels)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `fmt ` fields a fixture writes, so a test states only what it changes.
    struct Fmt {
        channels: u16,
        sample_rate: u32,
        byte_rate: u32,
        block_align: u16,
        bits: u16,
        data_len: u32,
    }

    /// A one-second 48 kHz 24-bit stereo take.
    fn fmt() -> Fmt {
        Fmt {
            channels: 2,
            sample_rate: 48_000,
            byte_rate: 192_000,
            block_align: 6,
            bits: 24,
            data_len: 192_000,
        }
    }

    /// Build a WAVE file: a `fmt ` chunk, then a `data` chunk header with no payload.
    fn wav_bytes(fmt: &Fmt) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&fmt.channels.to_le_bytes());
        bytes.extend_from_slice(&fmt.sample_rate.to_le_bytes());
        bytes.extend_from_slice(&fmt.byte_rate.to_le_bytes());
        bytes.extend_from_slice(&fmt.block_align.to_le_bytes());
        bytes.extend_from_slice(&fmt.bits.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&fmt.data_len.to_le_bytes());
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        bytes
    }

    /// Build a WAVE file with `payload_len` zero bytes after the `data` header.
    fn wav_bytes_with_payload(fmt: &Fmt, payload_len: usize) -> Vec<u8> {
        let mut bytes = wav_bytes(fmt);
        bytes.resize(bytes.len() + payload_len, 0);
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        bytes
    }

    /// Build a WAVE file whose `fmt ` chunk is the extensible form with a channel mask.
    fn wav_extensible_bytes(mask: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&40_u32.to_le_bytes());
        bytes.extend_from_slice(&0xFFFE_u16.to_le_bytes());
        bytes.extend_from_slice(&6_u16.to_le_bytes());
        bytes.extend_from_slice(&48_000_u32.to_le_bytes());
        bytes.extend_from_slice(&576_000_u32.to_le_bytes());
        bytes.extend_from_slice(&12_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(&22_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(&mask.to_le_bytes());
        bytes.extend_from_slice(&[0_u8; 16]);
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&576_000_u32.to_le_bytes());
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        bytes
    }

    /// Write a fixture and return its path.
    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("write");
        path
    }

    #[test]
    fn probes_a_wave_header_without_reading_the_payload() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut header = fmt();
        header.data_len = 192_000;
        let path = write(
            dir.path(),
            "take.wav",
            &wav_bytes_with_payload(&header, 192_000),
        );

        let reply = probe_file(&path).expect("probe");

        assert_eq!(reply.path, path);
        assert_eq!(reply.source.format, "WAVE");
        assert_eq!(reply.source.sample_rate, 48_000);
        assert_eq!(reply.source.channels, 2);
        assert_eq!(reply.source.layout, "stereo");
        assert_eq!(reply.source.bits_per_sample, Some(24));
        assert_eq!(reply.source.duration_seconds, Some(1.0));
    }

    #[test]
    fn a_data_length_past_the_file_is_clamped_to_the_file_length() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut header = fmt();
        header.data_len = u32::MAX;
        let path = write(
            dir.path(),
            "take.wav",
            &wav_bytes_with_payload(&header, 1_000),
        );

        let reply = probe_file(&path).expect("probe");

        let duration = reply.source.duration_seconds.expect("duration");
        assert!(
            (duration - 1_000.0 / 192_000.0).abs() < 1e-9,
            "got {duration}"
        );
    }

    #[test]
    fn a_zero_byte_rate_reports_no_duration() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut header = fmt();
        header.byte_rate = 0;
        let path = write(dir.path(), "take.wav", &wav_bytes(&header));

        let reply = probe_file(&path).expect("probe");

        assert_eq!(reply.source.duration_seconds, None);
    }

    #[test]
    fn a_zero_length_data_chunk_reports_zero_duration() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut header = fmt();
        header.data_len = 0;
        let path = write(dir.path(), "take.wav", &wav_bytes(&header));

        let reply = probe_file(&path).expect("probe");

        assert_eq!(reply.source.duration_seconds, Some(0.0));
    }

    #[test]
    fn a_zero_bit_depth_reports_no_bit_depth() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut header = fmt();
        header.bits = 0;
        let path = write(dir.path(), "take.wav", &wav_bytes(&header));

        let reply = probe_file(&path).expect("probe");

        assert_eq!(reply.source.bits_per_sample, None);
    }

    #[test]
    fn a_zero_channel_count_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut header = fmt();
        header.channels = 0;
        let path = write(dir.path(), "take.wav", &wav_bytes(&header));

        let err = probe_file(&path).expect_err("zero channels");

        assert!(
            matches!(err, ShellError::Audio(slate_audio::AudioError::NoChannels)),
            "got {err:?}"
        );
    }

    #[test]
    fn a_zero_sample_rate_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut header = fmt();
        header.sample_rate = 0;
        let path = write(dir.path(), "take.wav", &wav_bytes(&header));

        let err = probe_file(&path).expect_err("zero rate");

        assert!(
            matches!(
                err,
                ShellError::Audio(slate_audio::AudioError::NoSampleRate)
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn an_extensible_header_reports_its_channel_mask_layout() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.wav", &wav_extensible_bytes(0x3F));

        let reply = probe_file(&path).expect("probe");

        assert_eq!(reply.source.channels, 6);
        assert_eq!(reply.source.layout, "5.1");
        assert_eq!(reply.source.bits_per_sample, Some(16));
    }

    #[test]
    fn a_wave_without_a_fmt_chunk_is_a_missing_chunk_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut bytes = b"RIFF\x04\x00\x00\x00WAVEdata\x00\x00\x00\x00".to_vec();
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        let path = write(dir.path(), "take.wav", &bytes);

        let err = probe_file(&path).expect_err("no fmt chunk");

        assert!(
            matches!(
                err,
                ShellError::Audio(slate_audio::AudioError::MissingChunk("fmt "))
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn a_fmt_chunk_shorter_than_sixteen_bytes_is_truncated() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut bytes = b"RIFF\x00\x00\x00\x00WAVE".to_vec();
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&8_u32.to_le_bytes());
        bytes.extend_from_slice(&[0_u8; 8]);
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        let path = write(dir.path(), "take.wav", &bytes);

        let err = probe_file(&path).expect_err("short fmt");

        assert!(
            matches!(
                err,
                ShellError::Audio(AudioError::Truncated {
                    chunk: "fmt ",
                    claimed: 16,
                    available: 8
                })
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn probes_a_fmt_chunk_past_the_probe_window() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut bytes = b"RIFF\x00\x00\x00\x00WAVE".to_vec();
        bytes.extend_from_slice(b"JUNK");
        bytes.extend_from_slice(&70_000_u32.to_le_bytes());
        bytes.extend_from_slice(&vec![0_u8; 70_000]);
        bytes.extend_from_slice(&wav_bytes(&fmt())[12..]);
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        let path = write(dir.path(), "take.wav", &bytes);

        let reply = probe_file(&path).expect("probe");

        assert_eq!(reply.source.sample_rate, 48_000);
        assert_eq!(reply.source.channels, 2);
        assert_eq!(reply.source.bits_per_sample, Some(24));
    }

    #[test]
    fn a_header_too_short_for_the_magic_falls_back_to_the_extension() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.wav", b"RIFF");

        let err = probe_file(&path).expect_err("short header");

        assert!(
            matches!(
                err,
                ShellError::Audio(slate_audio::AudioError::Truncated { chunk: "RIFF", .. })
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn a_header_that_names_no_container_is_an_unknown_container_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.bin", b"junk");

        let err = probe_file(&path).expect_err("unknown container");

        assert!(
            matches!(
                err,
                ShellError::Audio(slate_audio::AudioError::UnknownContainer { .. })
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn a_flac_header_is_refused_with_the_probe_unsupported_kind() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.flac", b"fLaC\x00\x00\x00\x22");

        let err = probe_file(&path).expect_err("flac header");

        assert!(
            matches!(err, ShellError::ProbeUnsupported { format: "FLAC" }),
            "got {err:?}"
        );
        assert_eq!(err.kind(), "probe_unsupported");
    }

    #[test]
    fn a_missing_file_is_an_io_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let err = probe_file(dir.path().join("absent.wav")).expect_err("missing file");

        assert!(
            matches!(err, ShellError::Audio(slate_audio::AudioError::Io { .. })),
            "got {err:?}"
        );
    }

    #[test]
    fn a_reply_serialises_every_field() {
        let reply = ProbeReply {
            path: PathBuf::from("/slates/take.wav"),
            source: ProbeSource {
                format: "WAVE",
                sample_rate: 48_000,
                channels: 2,
                layout: "stereo",
                bits_per_sample: Some(24),
                duration_seconds: Some(1.5),
            },
        };

        let json = serde_json::to_value(&reply).expect("serialise");

        assert_eq!(json["path"], "/slates/take.wav");
        assert_eq!(json["source"]["format"], "WAVE");
        assert_eq!(json["source"]["sample_rate"], 48_000);
        assert_eq!(json["source"]["channels"], 2);
        assert_eq!(json["source"]["layout"], "stereo");
        assert_eq!(json["source"]["bits_per_sample"], 24);
        assert_eq!(json["source"]["duration_seconds"], 1.5);
    }

    #[test]
    fn an_absent_bit_depth_serialises_as_null() {
        let source = ProbeSource {
            format: "WAVE",
            sample_rate: 48_000,
            channels: 1,
            layout: "mono",
            bits_per_sample: None,
            duration_seconds: Some(0.0),
        };

        let json = serde_json::to_value(&source).expect("serialise");

        assert!(json["bits_per_sample"].is_null());
    }

    #[test]
    fn an_absent_duration_serialises_as_null() {
        let source = ProbeSource {
            format: "WAVE",
            sample_rate: 48_000,
            channels: 1,
            layout: "mono",
            bits_per_sample: Some(16),
            duration_seconds: None,
        };

        let json = serde_json::to_value(&source).expect("serialise");

        assert!(json["duration_seconds"].is_null());
    }

    #[test]
    fn read_prefix_stops_at_the_probe_window() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.bin", &vec![7_u8; PROBE_HEADER_BYTES + 10]);

        let prefix = read_prefix(&path).expect("prefix");

        assert_eq!(prefix.len(), PROBE_HEADER_BYTES);
    }

    #[test]
    fn read_prefix_returns_a_short_file_whole() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.bin", b"RIFF");

        let prefix = read_prefix(&path).expect("prefix");

        assert_eq!(prefix, b"RIFF");
    }

    #[test]
    fn read_fmt_body_reports_a_chunk_past_the_file_end() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.wav", &wav_bytes(&fmt()));
        let chunk = Chunk {
            id: *b"fmt ",
            offset: 20,
            len: 1_000,
        };

        let err = read_fmt_body(&path, &chunk).expect_err("short body");

        assert!(
            matches!(
                err,
                AudioError::Truncated {
                    chunk: "fmt ",
                    claimed: 1_000,
                    available: 24
                }
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn read_fmt_body_reports_a_file_truncated_between_the_opens() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.wav", &wav_bytes(&fmt()));
        let walk = read_header(&path).expect("header");
        let chunk = walk
            .chunks
            .iter()
            .find(|chunk| &chunk.id == b"fmt ")
            .expect("fmt chunk")
            .clone();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open")
            .set_len(20)
            .expect("truncate");

        let err = read_fmt_body(&path, &chunk).expect_err("truncated between the opens");

        assert!(
            matches!(
                err,
                AudioError::Truncated {
                    chunk: "fmt ",
                    claimed: 16,
                    available: 0
                }
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn read_fmt_body_reports_an_unreadable_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let chunk = Chunk {
            id: *b"fmt ",
            offset: 20,
            len: 16,
        };

        let err = read_fmt_body(&dir.path().join("absent.wav"), &chunk).expect_err("missing file");

        assert!(matches!(err, AudioError::Io { .. }), "got {err:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_serialises_as_its_lossy_text() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // Built in memory rather than written to disk: APFS and HFS+ reject a non-UTF-8
        // name, so a fixture file would fail to create on macOS and test the filesystem
        // instead of the serialiser.
        let reply = ProbeReply {
            path: PathBuf::from(OsStr::from_bytes(b"take_\xff.wav")),
            source: ProbeSource {
                format: "WAV",
                sample_rate: 48_000,
                channels: 2,
                layout: "stereo",
                bits_per_sample: Some(24),
                duration_seconds: Some(1.0),
            },
        };

        let json = serde_json::to_value(&reply).expect("serialise");
        let text = json["path"].as_str().expect("path string");

        assert!(text.contains('\u{fffd}'), "got {text}");
    }
}
