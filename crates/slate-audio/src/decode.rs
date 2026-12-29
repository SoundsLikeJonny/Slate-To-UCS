//! Container dispatch and decoding for every format the review queue accepts.
//!
//! WAVE, BWF and RF64 keep their own decoder in [`crate::wav`], which also reads `bext`. FLAC,
//! MP3, OGG Vorbis and ADTS AAC go through `symphonia`. The magic bytes decide the format first
//! and the extension second, because a recorder writes the extension and a rename or a copy can
//! leave it wrong.

use std::ffi::OsStr;
use std::io::Cursor;
use std::path::Path;

use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

use crate::buffer::AudioBuffer;
use crate::error::AudioError;
use crate::layout::ChannelLayout;
use crate::wav::{self, BwfMetadata, TakeInfo};

/// A container this crate can decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    /// RIFF/WAVE, including Broadcast Wave and RF64.
    Wav,
    /// Native FLAC.
    Flac,
    /// MPEG audio, which in practice means MP3.
    Mp3,
    /// OGG with a Vorbis stream inside it.
    OggVorbis,
    /// ADTS AAC.
    Aac,
}

impl AudioFormat {
    /// Every format the dispatcher recognises.
    pub const ALL: &'static [Self] =
        &[Self::Wav, Self::Flac, Self::Mp3, Self::OggVorbis, Self::Aac];

    /// The name the review UI and the error messages use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wav => "WAVE",
            Self::Flac => "FLAC",
            Self::Mp3 => "MP3",
            Self::OggVorbis => "OGG Vorbis",
            Self::Aac => "AAC",
        }
    }

    /// The lower-case extension, without the dot.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
            Self::OggVorbis => "ogg",
            Self::Aac => "aac",
        }
    }

    /// The format a file header names, or `None` when the header is not one of ours.
    ///
    /// MPEG audio and ADTS AAC share the eleven-bit frame sync, so the layer bits separate
    /// them: a layer of zero is the reserved value ADTS uses.
    #[must_use]
    pub fn from_magic(header: &[u8]) -> Option<Self> {
        if header.len() >= 12
            && matches!(&header[..4], b"RIFF" | b"RF64")
            && &header[8..12] == b"WAVE"
        {
            return Some(Self::Wav);
        }
        if header.starts_with(b"fLaC") {
            return Some(Self::Flac);
        }
        if header.starts_with(b"OggS") {
            return Some(Self::OggVorbis);
        }
        if header.starts_with(b"ID3") {
            return Some(Self::Mp3);
        }
        if header.len() >= 2 && header[0] == 0xFF && header[1] & 0xE0 == 0xE0 {
            let layer = (header[1] >> 1) & 0x03;
            return Some(if layer == 0 { Self::Aac } else { Self::Mp3 });
        }
        None
    }

    /// The format an extension names, or `None` when it names something else.
    ///
    /// The comparison ignores case, because a recorder on Windows writes `.WAV` as readily as
    /// `.wav`.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        if extension.eq_ignore_ascii_case("wav")
            || extension.eq_ignore_ascii_case("bwf")
            || extension.eq_ignore_ascii_case("rf64")
        {
            return Some(Self::Wav);
        }
        if extension.eq_ignore_ascii_case("flac") {
            return Some(Self::Flac);
        }
        if extension.eq_ignore_ascii_case("mp3") {
            return Some(Self::Mp3);
        }
        if extension.eq_ignore_ascii_case("ogg") || extension.eq_ignore_ascii_case("oga") {
            return Some(Self::OggVorbis);
        }
        if extension.eq_ignore_ascii_case("aac") {
            return Some(Self::Aac);
        }
        None
    }
}

/// What a decoded file is, as the review table displays it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceInfo {
    /// The container the file was decoded as.
    pub format: AudioFormat,
    /// The sample rate in hertz.
    pub sample_rate: u32,
    /// The channel count.
    pub channels: u16,
    /// The channel arrangement, named where the container declares one.
    pub layout: ChannelLayout,
    /// The container width in bits, when the decoder reports one.
    pub bits_per_sample: Option<u32>,
    /// The duration in seconds, measured from the decoded frames.
    pub duration_seconds: f64,
}

impl SourceInfo {
    /// Describe a decoded buffer.
    fn from_buffer(
        format: AudioFormat,
        audio: &AudioBuffer,
        bits_per_sample: Option<u32>,
        layout: ChannelLayout,
    ) -> Self {
        Self {
            format,
            sample_rate: audio.sample_rate(),
            channels: audio.channels(),
            layout,
            bits_per_sample,
            duration_seconds: audio.duration_seconds(),
        }
    }
}

/// A decoded file: the samples, what they came from, and any BWF metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedFile {
    /// The decoded samples.
    pub audio: AudioBuffer,
    /// The container, rate, layout and duration.
    pub source: SourceInfo,
    /// The `bext` fields, which only a WAVE file carries.
    pub bwf: Option<BwfMetadata>,
    /// One entry per take, which only a polywav or an iXML take list produces.
    pub takes: Vec<TakeInfo>,
}

/// Decide which container a file holds from its header and, failing that, its extension.
///
/// # Errors
///
/// Returns [`AudioError::FormatMismatch`] when the header and the extension name different
/// containers, and [`AudioError::UnknownContainer`] when neither names one this crate decodes.
pub fn detect(header: &[u8], extension: Option<&str>) -> Result<AudioFormat, AudioError> {
    let magic = AudioFormat::from_magic(header);
    let named = extension.and_then(AudioFormat::from_extension);
    match (magic, named) {
        (Some(magic), Some(named)) if magic != named => Err(AudioError::FormatMismatch {
            magic: magic.as_str(),
            extension: named.extension().to_string(),
        }),
        (Some(magic), _) => Ok(magic),
        (None, Some(named)) => Ok(named),
        (None, None) => Err(AudioError::UnknownContainer {
            magic: header.iter().take(4).copied().collect(),
            extension: extension.map(str::to_string),
            supported: supported_containers(),
        }),
    }
}

/// The containers this build decodes, as an error message lists them.
pub(crate) fn supported_containers() -> String {
    #[cfg(feature = "ffmpeg-sidecar")]
    let extra = ["any container ffmpeg can read"];
    #[cfg(not(feature = "ffmpeg-sidecar"))]
    let extra: [&str; 0] = [];

    let mut names: Vec<&str> = AudioFormat::ALL
        .iter()
        .map(|format| format.as_str())
        .collect();
    names.extend(extra);
    join_names(&names)
}

/// Join names the way a sentence lists them.
fn join_names(names: &[&str]) -> String {
    match names.split_last() {
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Decode an audio file from memory.
///
/// `extension` is the file's extension without the dot, when it has one. It is consulted only
/// when the header names no container.
///
/// # Errors
///
/// Returns everything [`detect`] returns, [`AudioError::Io`] is not raised here, and the
/// container variants of [`AudioError`] for a stream this decoder cannot read.
pub fn decode(bytes: &[u8], extension: Option<&str>) -> Result<DecodedFile, AudioError> {
    let format = detect(bytes, extension)?;
    if format == AudioFormat::Wav {
        let file = wav::parse(bytes)?;
        let source = SourceInfo::from_buffer(
            format,
            &file.audio,
            file.bits_per_sample.map(u32::from),
            file.layout,
        );
        return Ok(DecodedFile {
            audio: file.audio,
            source,
            bwf: file.bwf,
            takes: file.takes,
        });
    }
    let (audio, bits_per_sample) = decode_symphonia(bytes, format)?;
    let source = SourceInfo::from_buffer(
        format,
        &audio,
        bits_per_sample,
        ChannelLayout::from_channels(audio.channels()),
    );
    Ok(DecodedFile {
        audio,
        source,
        bwf: None,
        takes: Vec::new(),
    })
}

/// Decode an audio file from disk, taking the extension from the path.
///
/// The file is read into memory, so one larger than [`crate::MAX_DECODE_BYTES`] is refused
/// rather than exhausting memory.
///
/// # Errors
///
/// Returns [`AudioError::Io`] when the file cannot be read,
/// [`AudioError::FileTooLarge`] when it is past the decode limit, and everything [`decode`]
/// returns.
pub fn decode_path(path: impl AsRef<Path>) -> Result<DecodedFile, AudioError> {
    let path = path.as_ref();
    let bytes = crate::wav::read_bounded(path)?;
    let extension = path.extension().and_then(OsStr::to_str);
    decode(&bytes, extension)
}

/// Decode a FLAC, MP3, OGG Vorbis or ADTS AAC stream, returning the samples and the bit depth.
fn decode_symphonia(
    bytes: &[u8],
    format: AudioFormat,
) -> Result<(AudioBuffer, Option<u32>), AudioError> {
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(bytes)),
        MediaSourceStreamOptions::default(),
    );
    let mut hint = Hint::new();
    hint.with_extension(format.extension());
    let mut reader = symphonia::default::get_probe()
        .probe(
            &hint,
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| probe_error(format, &error))?;

    let (track_id, params) = audio_track(format, reader.default_track(TrackType::Audio))?;
    let bits_per_sample = params.bits_per_sample;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|error| stream_error(format, &error))?;

    let mut samples: Vec<f32> = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();
    let mut layout: Option<(u32, usize)> = None;

    loop {
        let packet = match reader.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => break,
            Err(error) => return Err(stream_error(format, &error)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // A single undecodable frame is a damaged take, not a lost one: keep the rest.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                continue;
            }
            Err(error) => return Err(stream_error(format, &error)),
        };
        if decoded.frames() == 0 {
            continue;
        }
        let spec = decoded.spec();
        layout = Some((spec.rate(), spec.channels().count()));
        decoded.copy_to_vec_interleaved(&mut scratch);
        samples.extend_from_slice(&scratch);
    }

    let (sample_rate, channels) = layout.ok_or_else(|| AudioError::CorruptStream {
        format: format.as_str(),
        detail: "no decodable audio frames".to_string(),
    })?;
    let audio = AudioBuffer::new(sample_rate, channel_count(format, channels)?, samples)?;
    Ok((audio, bits_per_sample))
}

/// The first audio track's identifier and codec parameters.
fn audio_track(
    format: AudioFormat,
    track: Option<&symphonia::core::formats::Track>,
) -> Result<(u32, AudioCodecParameters), AudioError> {
    let track = track.ok_or_else(|| AudioError::UnsupportedCodec {
        format: format.as_str(),
        codec: "no audio track".to_string(),
    })?;
    match track.codec_params.as_ref() {
        Some(CodecParameters::Audio(params)) => Ok((track.id, params.clone())),
        _ => Err(AudioError::UnsupportedCodec {
            format: format.as_str(),
            codec: "no audio codec parameters".to_string(),
        }),
    }
}

/// Narrow a decoded channel count to the width [`AudioBuffer`] stores.
fn channel_count(format: AudioFormat, channels: usize) -> Result<u16, AudioError> {
    u16::try_from(channels).map_err(|_| AudioError::CorruptStream {
        format: format.as_str(),
        detail: format!("channel count {channels} does not fit in 16 bits"),
    })
}

/// Turn a probe failure into the variant the review UI can act on.
///
/// A probe that finds no reader means the bytes are not the container the extension claimed,
/// which is a corrupt file rather than a codec this build lacks.
fn probe_error(format: AudioFormat, error: &SymphoniaError) -> AudioError {
    match error {
        SymphoniaError::Unsupported(detail) => AudioError::CorruptStream {
            format: format.as_str(),
            detail: format!("not a readable {} stream: {detail}", format.as_str()),
        },
        other => stream_error(format, other),
    }
}

/// Turn a `symphonia` error into the variant the review UI can act on.
fn stream_error(format: AudioFormat, error: &SymphoniaError) -> AudioError {
    let name = format.as_str();
    match error {
        SymphoniaError::IoError(source) if source.kind() == std::io::ErrorKind::UnexpectedEof => {
            AudioError::TruncatedStream {
                format: name,
                detail: source.to_string(),
            }
        }
        SymphoniaError::IoError(source) => AudioError::CorruptStream {
            format: name,
            detail: source.to_string(),
        },
        SymphoniaError::DecodeError(detail) => AudioError::CorruptStream {
            format: name,
            detail: (*detail).to_string(),
        },
        SymphoniaError::Unsupported(feature) => AudioError::UnsupportedCodec {
            format: name,
            codec: (*feature).to_string(),
        },
        SymphoniaError::LimitError(limit) => AudioError::CorruptStream {
            format: name,
            detail: format!("limit reached: {limit}"),
        },
        SymphoniaError::SeekError(kind) => AudioError::CorruptStream {
            format: name,
            detail: format!("seek failed: {kind:?}"),
        },
        SymphoniaError::ResetRequired => AudioError::CorruptStream {
            format: name,
            detail: "decoder reset required".to_string(),
        },
        _ => AudioError::CorruptStream {
            format: name,
            detail: error.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_has_a_name_and_an_extension() {
        assert_eq!(AudioFormat::ALL.len(), 5);
        for format in AudioFormat::ALL {
            assert!(!format.as_str().is_empty(), "{format:?} has no name");
            assert!(
                !format.extension().is_empty(),
                "{format:?} has no extension"
            );
            assert_eq!(format.extension(), format.extension().to_lowercase());
        }
    }

    #[test]
    fn names_and_extensions_are_distinct() {
        let names: Vec<&str> = AudioFormat::ALL.iter().map(|f| f.as_str()).collect();
        let extensions: Vec<&str> = AudioFormat::ALL.iter().map(|f| f.extension()).collect();

        assert_eq!(
            names.len(),
            names.iter().collect::<std::collections::HashSet<_>>().len()
        );
        assert_eq!(
            extensions.len(),
            extensions
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
        );
    }

    #[test]
    fn magic_bytes_name_every_container() {
        let cases: [(&[u8], AudioFormat); 6] = [
            (b"RIFF\x00\x00\x00\x00WAVE", AudioFormat::Wav),
            (b"RF64\xff\xff\xff\xffWAVE", AudioFormat::Wav),
            (b"fLaC\x00\x00\x00\x22", AudioFormat::Flac),
            (b"OggS\x00\x02\x00\x00", AudioFormat::OggVorbis),
            (b"ID3\x04\x00\x00\x00\x00\x00\x00", AudioFormat::Mp3),
            (&[0xFF, 0xFB, 0x90, 0x00], AudioFormat::Mp3),
        ];

        for (header, expected) in cases {
            assert_eq!(
                AudioFormat::from_magic(header),
                Some(expected),
                "{header:?}"
            );
        }
    }

    #[test]
    fn a_reserved_layer_names_adts_aac() {
        assert_eq!(
            AudioFormat::from_magic(&[0xFF, 0xF1, 0x50, 0x80]),
            Some(AudioFormat::Aac)
        );
        assert_eq!(
            AudioFormat::from_magic(&[0xFF, 0xF9, 0x50, 0x80]),
            Some(AudioFormat::Aac)
        );
    }

    #[test]
    fn a_foreign_or_short_header_names_nothing() {
        assert_eq!(AudioFormat::from_magic(&[]), None);
        assert_eq!(AudioFormat::from_magic(b"RIF"), None);
        assert_eq!(AudioFormat::from_magic(b"RIFF\x00\x00\x00\x00AVI "), None);
        assert_eq!(AudioFormat::from_magic(b"this is not audio"), None);
        assert_eq!(AudioFormat::from_magic(&[0xFF]), None);
        assert_eq!(AudioFormat::from_magic(&[0x00, 0x00]), None);
    }

    #[test]
    fn extensions_name_every_container_whatever_the_case() {
        let cases = [
            ("wav", AudioFormat::Wav),
            ("WAV", AudioFormat::Wav),
            ("bwf", AudioFormat::Wav),
            ("rf64", AudioFormat::Wav),
            ("flac", AudioFormat::Flac),
            ("FLAC", AudioFormat::Flac),
            ("mp3", AudioFormat::Mp3),
            ("ogg", AudioFormat::OggVorbis),
            ("oga", AudioFormat::OggVorbis),
            ("aac", AudioFormat::Aac),
        ];

        for (extension, expected) in cases {
            assert_eq!(
                AudioFormat::from_extension(extension),
                Some(expected),
                "{extension}"
            );
        }
    }

    #[test]
    fn an_unknown_extension_names_nothing() {
        assert_eq!(AudioFormat::from_extension("txt"), None);
        assert_eq!(AudioFormat::from_extension(""), None);
        assert_eq!(AudioFormat::from_extension("m4a"), None);
    }

    #[test]
    fn the_header_decides_when_it_names_a_container() {
        let format = detect(b"fLaC\x00\x00\x00\x22", Some("mp3")).expect_err("disagreement");
        assert!(
            matches!(
                format,
                AudioError::FormatMismatch {
                    magic: "FLAC",
                    ref extension
                } if extension == "mp3"
            ),
            "got {format:?}"
        );
    }

    #[test]
    fn the_header_wins_when_no_extension_is_given() {
        assert_eq!(
            detect(b"fLaC\x00\x00\x00\x22", None).expect("detected"),
            AudioFormat::Flac
        );
    }

    #[test]
    fn the_extension_decides_when_the_header_names_nothing() {
        assert_eq!(
            detect(b"not audio at all", Some("flac")).expect("detected"),
            AudioFormat::Flac
        );
    }

    #[test]
    fn agreement_between_header_and_extension_is_accepted() {
        assert_eq!(
            detect(b"OggS\x00\x02\x00\x00", Some("OGG")).expect("detected"),
            AudioFormat::OggVorbis
        );
    }

    #[test]
    fn neither_header_nor_extension_is_rejected_with_the_first_bytes() {
        let error = detect(b"junkjunk", Some("txt")).expect_err("unknown");

        assert!(
            matches!(
                &error,
                AudioError::UnknownContainer { magic, extension, .. }
                    if magic == b"junk" && extension.as_deref() == Some("txt")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_short_unknown_header_reports_only_the_bytes_it_has() {
        let error = detect(b"ab", None).expect_err("unknown");

        assert!(
            matches!(
                &error,
                AudioError::UnknownContainer { magic, extension, .. }
                    if magic == b"ab" && extension.is_none()
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn an_unknown_container_says_what_is_supported() {
        let error = detect(b"junk", Some("m4a")).expect_err("unknown");

        assert!(
            matches!(
                &error,
                AudioError::UnknownContainer { supported, .. }
                    if supported.contains("WAVE") && supported.contains("AAC")
            ),
            "got {error:?}"
        );
        assert!(
            error.to_string().contains("supported containers are"),
            "got {error}"
        );
    }

    #[test]
    fn the_supported_list_names_every_decoded_container() {
        let supported = supported_containers();

        for format in AudioFormat::ALL {
            assert!(
                supported.contains(format.as_str()),
                "{supported} omits {}",
                format.as_str()
            );
        }
    }

    #[cfg(feature = "ffmpeg-sidecar")]
    #[test]
    fn the_supported_list_names_the_ffmpeg_fallback() {
        assert!(
            supported_containers().ends_with("and any container ffmpeg can read"),
            "got {}",
            supported_containers()
        );
    }

    #[cfg(not(feature = "ffmpeg-sidecar"))]
    #[test]
    fn the_supported_list_stops_at_the_built_in_containers() {
        assert_eq!(
            supported_containers(),
            "WAVE, FLAC, MP3, OGG Vorbis and AAC"
        );
    }

    #[test]
    fn an_empty_name_list_joins_to_nothing() {
        assert_eq!(join_names(&[]), "");
    }

    #[test]
    fn a_single_name_is_not_prefixed_with_and() {
        assert_eq!(join_names(&["WAVE"]), "WAVE");
    }

    #[test]
    fn several_names_are_joined_with_commas_and_a_final_and() {
        assert_eq!(join_names(&["WAVE", "FLAC", "MP3"]), "WAVE, FLAC and MP3");
    }

    #[cfg(not(feature = "ffmpeg-sidecar"))]
    #[test]
    fn the_ffmpeg_fallback_is_off_by_default() {
        let manifest = include_str!("../Cargo.toml");

        assert!(
            manifest.contains("default = []"),
            "the default feature set is not empty"
        );
        assert!(
            manifest.contains("ffmpeg-sidecar = []"),
            "the feature is not declared"
        );
    }

    #[test]
    fn a_channel_count_that_fits_is_kept() {
        assert_eq!(channel_count(AudioFormat::Flac, 1).expect("count"), 1);
        assert_eq!(
            channel_count(AudioFormat::Flac, usize::from(u16::MAX)).expect("count"),
            u16::MAX
        );
    }

    #[test]
    fn a_channel_count_past_sixteen_bits_is_rejected() {
        let error = channel_count(AudioFormat::Flac, usize::from(u16::MAX) + 1).expect_err("wide");

        assert!(
            matches!(
                &error,
                AudioError::CorruptStream { format: "FLAC", detail }
                    if detail.contains("65536")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_probe_that_finds_no_reader_is_a_corrupt_stream() {
        let error = probe_error(
            AudioFormat::Flac,
            &SymphoniaError::Unsupported("core (probe): no suitable format reader found"),
        );

        assert!(
            matches!(
                error,
                AudioError::CorruptStream {
                    format: "FLAC",
                    ref detail
                } if detail.contains("no suitable format reader found")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_probe_io_error_keeps_its_stream_mapping() {
        let error = probe_error(
            AudioFormat::Mp3,
            &SymphoniaError::IoError(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected end of stream",
            )),
        );

        assert!(
            matches!(error, AudioError::TruncatedStream { format: "MP3", .. }),
            "got {error:?}"
        );
    }

    #[test]
    fn an_io_error_at_the_end_of_the_stream_is_a_truncation() {
        let error = stream_error(
            AudioFormat::Mp3,
            &SymphoniaError::IoError(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected end of stream",
            )),
        );

        assert!(
            matches!(
                error,
                AudioError::TruncatedStream {
                    format: "MP3",
                    ref detail
                } if detail.contains("unexpected end of stream")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn any_other_io_error_is_a_corrupt_stream() {
        let error = stream_error(
            AudioFormat::Mp3,
            &SymphoniaError::IoError(std::io::Error::other("disk on fire")),
        );

        assert!(
            matches!(
                error,
                AudioError::CorruptStream {
                    format: "MP3",
                    ref detail
                } if detail.contains("disk on fire")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_decode_error_is_a_corrupt_stream() {
        let error = stream_error(
            AudioFormat::OggVorbis,
            &SymphoniaError::DecodeError("bad packet"),
        );

        assert!(
            matches!(
                error,
                AudioError::CorruptStream {
                    format: "OGG Vorbis",
                    ref detail
                } if detail == "bad packet"
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn an_unsupported_feature_is_an_unsupported_codec() {
        let error = stream_error(
            AudioFormat::OggVorbis,
            &SymphoniaError::Unsupported("core (codec): unsupported audio codec"),
        );

        assert!(
            matches!(
                error,
                AudioError::UnsupportedCodec {
                    format: "OGG Vorbis",
                    ref codec
                } if codec.contains("unsupported audio codec")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_reached_limit_is_a_corrupt_stream() {
        let error = stream_error(
            AudioFormat::Aac,
            &SymphoniaError::LimitError("max frames per packet"),
        );

        assert!(
            matches!(
                error,
                AudioError::CorruptStream {
                    format: "AAC",
                    ref detail
                } if detail.contains("max frames per packet")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_seek_error_is_a_corrupt_stream() {
        let error = stream_error(
            AudioFormat::Flac,
            &SymphoniaError::SeekError(symphonia::core::errors::SeekErrorKind::Unseekable),
        );

        assert!(
            matches!(
                error,
                AudioError::CorruptStream {
                    format: "FLAC",
                    ref detail
                } if detail.contains("Unseekable")
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_reset_request_is_a_corrupt_stream() {
        let error = stream_error(AudioFormat::Flac, &SymphoniaError::ResetRequired);

        assert!(
            matches!(
                error,
                AudioError::CorruptStream {
                    format: "FLAC",
                    ref detail
                } if detail == "decoder reset required"
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn a_track_without_audio_parameters_is_an_unsupported_codec() {
        let mut track = symphonia::core::formats::Track::new(0);

        let error = audio_track(AudioFormat::Flac, Some(&track)).expect_err("no parameters");

        assert!(
            matches!(
                error,
                AudioError::UnsupportedCodec {
                    format: "FLAC",
                    ref codec
                } if codec.contains("no audio codec parameters")
            ),
            "got {error:?}"
        );
        track.id = 1;
    }

    #[test]
    fn a_container_without_an_audio_track_is_an_unsupported_codec() {
        let error = audio_track(AudioFormat::Aac, None).expect_err("no track");

        assert!(
            matches!(
                error,
                AudioError::UnsupportedCodec {
                    format: "AAC",
                    ref codec
                } if codec == "no audio track"
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn an_audio_track_yields_its_id_and_parameters() {
        let mut params = AudioCodecParameters::new();
        params.sample_rate = Some(48_000);
        let mut track = symphonia::core::formats::Track::new(7);
        track.codec_params = Some(CodecParameters::Audio(params));

        let (id, parameters) = audio_track(AudioFormat::Flac, Some(&track)).expect("audio track");

        assert_eq!(id, 7);
        assert_eq!(parameters.sample_rate, Some(48_000));
    }

    #[test]
    fn source_info_follows_the_buffer() {
        let audio = AudioBuffer::new(48_000, 2, vec![0.0; 48_000]).expect("buffer");

        let info = SourceInfo::from_buffer(
            AudioFormat::Wav,
            &audio,
            Some(24),
            ChannelLayout::from_channels(audio.channels()),
        );

        assert_eq!(info.format, AudioFormat::Wav);
        assert_eq!(info.sample_rate, 48_000);
        assert_eq!(info.channels, 2);
        assert_eq!(info.layout, ChannelLayout::Stereo);
        assert_eq!(info.bits_per_sample, Some(24));
        assert!((info.duration_seconds - 0.5).abs() < 1e-12);
    }

    #[test]
    fn a_path_over_the_decode_limit_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("huge.wav");
        let file = std::fs::File::create(&path).expect("created");
        file.set_len(crate::MAX_DECODE_BYTES + 1)
            .expect("sparse length");
        drop(file);

        let error = decode_path(&path).expect_err("over the limit");

        assert!(matches!(
            error,
            AudioError::FileTooLarge { size, limit, .. }
                if size == crate::MAX_DECODE_BYTES + 1 && limit == crate::MAX_DECODE_BYTES
        ));
    }
}
