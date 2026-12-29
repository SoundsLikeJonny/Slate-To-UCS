//! Errors raised while decoding or resampling audio.

use thiserror::Error;

/// Everything that can go wrong turning a file on disk into mono 16 kHz samples.
///
/// Each variant names the file and the reason, because the review UI shows the message
/// next to the row that failed rather than in a modal.
#[derive(Debug, Error)]
pub enum AudioError {
    /// The file could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The path that was read.
        path: String,
        /// The underlying I/O error.
        source: std::io::Error,
    },

    /// The file does not start with a RIFF or RF64 container.
    #[error("not a RIFF or RF64 file: magic {0:?}")]
    NotRiff([u8; 4]),

    /// The container is RIFF-shaped but does not hold WAVE data.
    #[error("RIFF container is not WAVE: form type {0:?}")]
    NotWave([u8; 4]),

    /// A required chunk is absent.
    #[error("missing the {0} chunk")]
    MissingChunk(&'static str),

    /// A chunk claims more bytes than the file holds.
    #[error("{chunk} chunk claims {claimed} bytes but only {available} remain")]
    Truncated {
        /// The chunk identifier.
        chunk: &'static str,
        /// The size the chunk declared.
        claimed: u64,
        /// The bytes actually available.
        available: u64,
    },

    /// The sample format is not one this decoder implements.
    #[error("unsupported WAVE format tag {0:#06x}")]
    UnsupportedFormat(u16),

    /// The bit depth is not one this decoder implements for that format.
    #[error("unsupported bit depth {bits} for format tag {format:#06x}")]
    UnsupportedBitDepth {
        /// The format tag the file declared.
        format: u16,
        /// The container width in bits.
        bits: u16,
    },

    /// An RF64 file has no `ds64` chunk, so its 64-bit sizes are unknown.
    #[error("RF64 file has no ds64 chunk")]
    Rf64WithoutDs64,

    /// A file is larger than the decode path will read into memory.
    #[error("{path}: {size} bytes is over the {limit}-byte decode limit")]
    FileTooLarge {
        /// The path that was refused.
        path: String,
        /// The file's length in bytes.
        size: u64,
        /// The largest file the decode path accepts.
        limit: u64,
    },

    /// A header chunk is larger than the header reader will read into memory.
    #[error("{chunk} chunk is {size} bytes, over the {limit}-byte header limit")]
    OversizedChunk {
        /// The chunk identifier.
        chunk: &'static str,
        /// The size the chunk declared.
        size: u64,
        /// The largest header chunk the reader accepts.
        limit: u64,
    },

    /// The declared channel count is zero.
    #[error("channel count is zero")]
    NoChannels,

    /// The declared sample rate is zero.
    #[error("sample rate is zero")]
    NoSampleRate,

    /// The sample count is not a whole number of frames.
    #[error("{samples} samples is not a whole number of {channels}-channel frames")]
    RaggedFrames {
        /// The interleaved sample count.
        samples: usize,
        /// The channel count.
        channels: u16,
    },

    /// A channel index was out of range.
    #[error("channel {index} does not exist in a {channels}-channel buffer")]
    NoSuchChannel {
        /// The requested index.
        index: u16,
        /// The channel count.
        channels: u16,
    },

    /// A resample target rate was zero.
    #[error("cannot resample to {0} Hz")]
    BadTargetRate(u32),

    /// A voice detector reported a zero frame length.
    #[error("frame length is zero")]
    BadFrameLength,

    /// An energy threshold pair does not describe a range.
    #[error("energy ceiling {ceiling_db} dBFS is not above the floor {floor_db} dBFS")]
    BadThresholds {
        /// The floor the caller asked for, in dBFS.
        floor_db: f32,
        /// The ceiling the caller asked for, in dBFS.
        ceiling_db: f32,
    },

    /// The pinned Silero model could not be read.
    #[error("cannot read the Silero model at {path}")]
    ModelUnavailable {
        /// The path that was read.
        path: String,
    },

    /// A downmix policy was asked to fold a channel count it does not describe.
    #[error(
        "cannot downmix {channels} channels with the {policy} policy, which covers {expected}"
    )]
    ChannelCountMismatch {
        /// The policy that refused the buffer.
        policy: &'static str,
        /// The channel count the policy describes.
        expected: u16,
        /// The channel count the buffer carried.
        channels: u16,
    },

    /// A polywav's data chunks do not divide its channel count into whole takes.
    #[error("{data_chunks} data chunks cannot split {channels} channels into whole takes")]
    PolywavChannelMismatch {
        /// The channel count the `fmt ` chunk declared.
        channels: u16,
        /// The number of `data` chunks in the file.
        data_chunks: usize,
    },

    /// A scan root is missing or is not a directory.
    #[error("not a directory: {path}")]
    NotADirectory {
        /// The path that was scanned.
        path: String,
    },

    /// A container this decoder recognises holds a stream it cannot read.
    #[error("{format} stream is corrupt: {detail}")]
    CorruptStream {
        /// The container the file named.
        format: &'static str,
        /// What the decoder reported.
        detail: String,
    },

    /// The container is supported but the codec inside it is not.
    #[error("{format} stream carries an unsupported codec: {codec}")]
    UnsupportedCodec {
        /// The container the file named.
        format: &'static str,
        /// The codec or feature the decoder refused.
        codec: String,
    },

    /// The file ends before the stream does.
    #[error("{format} stream is truncated: {detail}")]
    TruncatedStream {
        /// The container the file named.
        format: &'static str,
        /// What the decoder reported.
        detail: String,
    },

    /// The header and the extension name different containers.
    #[error("file header names {magic} but the extension is .{extension}")]
    FormatMismatch {
        /// The container the header named.
        magic: &'static str,
        /// The extension, without the dot.
        extension: String,
    },

    /// Neither the header nor the extension names a container this build decodes.
    #[error("{}", unknown_container_message(.magic, .extension, .supported))]
    UnknownContainer {
        /// The first bytes of the file, up to four.
        magic: Vec<u8>,
        /// The extension the file carried, when it had one.
        extension: Option<String>,
        /// The containers this build decodes.
        supported: String,
    },

    /// The ffmpeg fallback is enabled but its binary could not be started.
    #[cfg(feature = "ffmpeg-sidecar")]
    #[error("cannot run {binary}: {detail}; install ffmpeg or set {setting}")]
    FfmpegUnavailable {
        /// The binary that was run.
        binary: String,
        /// The environment variable that names the binary.
        setting: &'static str,
        /// What the operating system reported.
        detail: String,
    },

    /// ffmpeg ran but did not produce a decodable stream.
    #[cfg(feature = "ffmpeg-sidecar")]
    #[error("ffmpeg could not convert the file: {detail}")]
    FfmpegFailed {
        /// What ffmpeg reported.
        detail: String,
    },
}

/// The message for a container neither the header nor the extension named.
fn unknown_container_message(magic: &[u8], extension: &Option<String>, supported: &str) -> String {
    let named = match extension {
        Some(extension) => format!(" with extension .{extension}"),
        None => String::new(),
    };
    format!(
        "unrecognised audio container{named}: first bytes {magic:02x?}; \
         supported containers are {supported}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_the_file_and_the_reason() {
        let error = AudioError::Io {
            path: "take.wav".into(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "no such file"),
        };

        assert_eq!(error.to_string(), "take.wav: no such file");
    }

    #[test]
    fn a_truncated_chunk_reports_both_sizes() {
        let error = AudioError::Truncated {
            chunk: "data",
            claimed: 4096,
            available: 12,
        };

        assert_eq!(
            error.to_string(),
            "data chunk claims 4096 bytes but only 12 remain"
        );
    }

    #[test]
    fn a_ragged_frame_count_names_both_numbers() {
        let error = AudioError::RaggedFrames {
            samples: 7,
            channels: 2,
        };

        assert_eq!(
            error.to_string(),
            "7 samples is not a whole number of 2-channel frames"
        );
    }

    #[test]
    fn an_unsupported_bit_depth_names_the_format() {
        let error = AudioError::UnsupportedBitDepth {
            format: 1,
            bits: 12,
        };

        assert_eq!(
            error.to_string(),
            "unsupported bit depth 12 for format tag 0x0001"
        );
    }

    #[test]
    fn a_channel_count_mismatch_names_the_policy_and_both_counts() {
        let error = AudioError::ChannelCountMismatch {
            policy: "quad",
            expected: 4,
            channels: 6,
        };

        assert_eq!(
            error.to_string(),
            "cannot downmix 6 channels with the quad policy, which covers 4"
        );
    }

    #[test]
    fn a_polywav_channel_mismatch_names_both_numbers() {
        let error = AudioError::PolywavChannelMismatch {
            channels: 8,
            data_chunks: 3,
        };

        assert_eq!(
            error.to_string(),
            "3 data chunks cannot split 8 channels into whole takes"
        );
    }

    #[test]
    fn a_file_over_the_decode_limit_names_both_sizes() {
        let error = AudioError::FileTooLarge {
            path: "takes/big.wav".into(),
            size: 5_000_000_000,
            limit: 1_073_741_824,
        };

        assert_eq!(
            error.to_string(),
            "takes/big.wav: 5000000000 bytes is over the 1073741824-byte decode limit"
        );
    }

    #[test]
    fn an_oversized_header_chunk_names_the_chunk_and_both_sizes() {
        let error = AudioError::OversizedChunk {
            chunk: "iXML",
            size: 2_097_152,
            limit: 1_048_576,
        };

        assert_eq!(
            error.to_string(),
            "iXML chunk is 2097152 bytes, over the 1048576-byte header limit"
        );
    }

    #[test]
    fn a_zero_frame_length_says_so() {
        assert_eq!(
            AudioError::BadFrameLength.to_string(),
            "frame length is zero"
        );
    }

    #[test]
    fn an_inverted_threshold_pair_names_both_bounds() {
        let error = AudioError::BadThresholds {
            floor_db: -20.0,
            ceiling_db: -50.0,
        };

        assert_eq!(
            error.to_string(),
            "energy ceiling -50 dBFS is not above the floor -20 dBFS"
        );
    }

    #[test]
    fn a_missing_model_names_the_path() {
        let error = AudioError::ModelUnavailable {
            path: "models/silero_vad.onnx".into(),
        };

        assert_eq!(
            error.to_string(),
            "cannot read the Silero model at models/silero_vad.onnx"
        );
    }

    #[test]
    fn a_scan_root_that_is_not_a_directory_names_the_path() {
        let error = AudioError::NotADirectory {
            path: "takes/notes.txt".into(),
        };

        assert_eq!(error.to_string(), "not a directory: takes/notes.txt");
    }

    #[test]
    fn a_corrupt_stream_names_the_container_and_the_reason() {
        let error = AudioError::CorruptStream {
            format: "FLAC",
            detail: "malformed frame header".into(),
        };

        assert_eq!(
            error.to_string(),
            "FLAC stream is corrupt: malformed frame header"
        );
    }

    #[test]
    fn an_unsupported_codec_names_the_container_and_the_codec() {
        let error = AudioError::UnsupportedCodec {
            format: "OGG Vorbis",
            codec: "core (codec): unsupported audio codec".into(),
        };

        assert_eq!(
            error.to_string(),
            "OGG Vorbis stream carries an unsupported codec: \
             core (codec): unsupported audio codec"
        );
    }

    #[test]
    fn a_truncated_stream_names_the_container_and_the_reason() {
        let error = AudioError::TruncatedStream {
            format: "MP3",
            detail: "unexpected end of stream".into(),
        };

        assert_eq!(
            error.to_string(),
            "MP3 stream is truncated: unexpected end of stream"
        );
    }

    #[test]
    fn a_format_mismatch_names_both_containers() {
        let error = AudioError::FormatMismatch {
            magic: "WAVE",
            extension: "flac".into(),
        };

        assert_eq!(
            error.to_string(),
            "file header names WAVE but the extension is .flac"
        );
    }

    #[test]
    fn an_unknown_container_reports_the_first_bytes_in_hex() {
        let error = AudioError::UnknownContainer {
            magic: b"junk".to_vec(),
            extension: None,
            supported: "WAVE and FLAC".into(),
        };

        assert_eq!(
            error.to_string(),
            "unrecognised audio container: first bytes [6a, 75, 6e, 6b]; \
             supported containers are WAVE and FLAC"
        );
    }

    #[test]
    fn an_unknown_container_names_the_extension_it_carried() {
        let error = AudioError::UnknownContainer {
            magic: b"junk".to_vec(),
            extension: Some("m4a".into()),
            supported: "WAVE and FLAC".into(),
        };

        assert_eq!(
            error.to_string(),
            "unrecognised audio container with extension .m4a: first bytes [6a, 75, 6e, 6b]; \
             supported containers are WAVE and FLAC"
        );
    }

    #[cfg(feature = "ffmpeg-sidecar")]
    #[test]
    fn a_missing_ffmpeg_names_the_binary_and_the_setting() {
        let error = AudioError::FfmpegUnavailable {
            binary: "ffmpeg".into(),
            setting: "SLATE_FFMPEG",
            detail: "No such file or directory (os error 2)".into(),
        };

        assert_eq!(
            error.to_string(),
            "cannot run ffmpeg: No such file or directory (os error 2); \
             install ffmpeg or set SLATE_FFMPEG"
        );
    }

    #[cfg(feature = "ffmpeg-sidecar")]
    #[test]
    fn a_failed_conversion_names_what_ffmpeg_reported() {
        let error = AudioError::FfmpegFailed {
            detail: "ffmpeg exited with exit status: 1: Invalid data found".into(),
        };

        assert_eq!(
            error.to_string(),
            "ffmpeg could not convert the file: \
             ffmpeg exited with exit status: 1: Invalid data found"
        );
    }
}
