//! RIFF/WAVE, BWF, RF64 and polywav decoding.
//!
//! Field recorders write four shapes this module has to accept: plain WAVE, Broadcast Wave
//! with a `bext` chunk carrying the slate description and a sample-accurate time reference,
//! RF64 for anything past 4 GB, and polywav, which splits a multitrack take across several
//! `data` chunks and lists the takes in iXML. The chunk walker is shared, so a file that mixes
//! them (an RF64 BWF, which is what a 96 kHz 24-bit multitrack recorder produces) decodes too.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::buffer::AudioBuffer;
use crate::error::AudioError;
use crate::layout::ChannelLayout;

/// Format tag for integer PCM.
const FORMAT_PCM: u16 = 0x0001;
/// Format tag for IEEE floating point.
const FORMAT_FLOAT: u16 = 0x0003;
/// Format tag for `WAVE_FORMAT_EXTENSIBLE`, whose real tag lives in the sub-format GUID.
const FORMAT_EXTENSIBLE: u16 = 0xFFFE;
/// The size the `bext` chunk must reach before the time reference is readable.
const BEXT_MIN_LEN: usize = 348;
/// The fixed part of a `bext` chunk, before the coding history.
const BEXT_HEADER_LEN: usize = 602;
/// Bytes per `cue ` entry.
const CUE_ENTRY_LEN: usize = 24;
/// The fixed part of a `smpl` chunk, before its loop list.
const SMPL_HEADER_LEN: usize = 36;
/// Bytes per `smpl` loop entry.
const SAMPLE_LOOP_LEN: usize = 24;

/// The largest file the decode path reads into memory, 1 GiB.
///
/// A decode holds the whole file and then expands it to one `f32` per sample, so the peak
/// is up to four times this for 8-bit PCM. A field recording past the limit is inspected
/// with [`read_header`] instead of being loaded.
pub const MAX_DECODE_BYTES: u64 = 1024 * 1024 * 1024;

/// The largest header chunk [`read_header`] reads into memory, 1 MiB.
///
/// `bext`, `iXML` and `fmt ` are kilobytes at most. A larger chunk before `data` is
/// skipped by its declared size rather than loaded.
pub const MAX_HEADER_CHUNK_BYTES: u64 = 1024 * 1024;

/// The Broadcast Wave fields the review UI shows and the exporter copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BwfMetadata {
    /// `bext` description, which field recorders fill with the slate.
    pub description: String,
    /// The recorder or company that wrote the file.
    pub originator: String,
    /// The originator's own reference, often the roll and take.
    pub originator_reference: String,
    /// Origination date as written, `YYYY-MM-DD`.
    pub origination_date: String,
    /// Origination time as written, `HH:MM:SS`.
    pub origination_time: String,
    /// Sample offset since midnight, the BWF time reference.
    pub time_reference: u64,
    /// The `bext` version, 1 or 2 for the loudness fields.
    pub version: u16,
    /// The 64-byte SMPTE UMID, all zero when the recorder wrote none.
    pub umid: [u8; 64],
    /// Integrated loudness in hundredths of an LU, from `bext` version 2.
    pub loudness_value: i16,
    /// Loudness range in hundredths of an LU.
    pub loudness_range: i16,
    /// Maximum true peak level in hundredths of a dBTP.
    pub max_true_peak_level: i16,
    /// Maximum momentary loudness in hundredths of an LUFS.
    pub max_momentary_loudness: i16,
    /// Maximum short-term loudness in hundredths of an LUFS.
    pub max_short_term_loudness: i16,
    /// The recorder's coding history, one `A=` line per encode.
    pub coding_history: String,
}

impl Default for BwfMetadata {
    fn default() -> Self {
        Self {
            description: String::new(),
            originator: String::new(),
            originator_reference: String::new(),
            origination_date: String::new(),
            origination_time: String::new(),
            time_reference: 0,
            version: 0,
            umid: [0; 64],
            loudness_value: 0,
            loudness_range: 0,
            max_true_peak_level: 0,
            max_momentary_loudness: 0,
            max_short_term_loudness: 0,
            coding_history: String::new(),
        }
    }
}

impl BwfMetadata {
    /// Whether every field is empty, which means the chunk carried nothing useful.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Serialise the chunk body, including the coding history when there is one.
    ///
    /// Text fields are truncated on a character boundary at their fixed width, so a
    /// description longer than 256 bytes loses its tail rather than producing invalid UTF-8.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![0_u8; BEXT_HEADER_LEN];
        write_field(&mut out[0..256], &self.description);
        write_field(&mut out[256..288], &self.originator);
        write_field(&mut out[288..320], &self.originator_reference);
        write_field(&mut out[320..330], &self.origination_date);
        write_field(&mut out[330..338], &self.origination_time);
        out[338..346].copy_from_slice(&self.time_reference.to_le_bytes());
        out[346..348].copy_from_slice(&self.version.to_le_bytes());
        out[348..412].copy_from_slice(&self.umid);
        out[412..414].copy_from_slice(&self.loudness_value.to_le_bytes());
        out[414..416].copy_from_slice(&self.loudness_range.to_le_bytes());
        out[416..418].copy_from_slice(&self.max_true_peak_level.to_le_bytes());
        out[418..420].copy_from_slice(&self.max_momentary_loudness.to_le_bytes());
        out[420..422].copy_from_slice(&self.max_short_term_loudness.to_le_bytes());
        out.extend_from_slice(self.coding_history.as_bytes());
        out
    }

    /// Serialise over an existing chunk body, keeping every field that did not change byte
    /// for byte.
    ///
    /// A recorder pads its text fields with spaces and its coding history with NULs, and the
    /// reader trims both, so writing a whole chunk from the parsed values would normalise
    /// padding the recordist never asked to change. A rewrite that only moves the slate goes
    /// through here instead, which leaves the time reference, the origination date and time,
    /// the originator, the originator reference, the UMID, the loudness values and the coding
    /// history exactly as the recorder wrote them.
    #[must_use]
    pub fn to_bytes_over(&self, original: &[u8]) -> Vec<u8> {
        let current = parse_bext(original);
        let mut out = original.to_vec();
        if out.len() < BEXT_HEADER_LEN {
            out.resize(BEXT_HEADER_LEN, 0);
        }
        if self.description != current.description {
            write_field(&mut out[0..256], &self.description);
        }
        if self.originator != current.originator {
            write_field(&mut out[256..288], &self.originator);
        }
        if self.originator_reference != current.originator_reference {
            write_field(&mut out[288..320], &self.originator_reference);
        }
        if self.origination_date != current.origination_date {
            write_field(&mut out[320..330], &self.origination_date);
        }
        if self.origination_time != current.origination_time {
            write_field(&mut out[330..338], &self.origination_time);
        }
        if self.time_reference != current.time_reference {
            out[338..346].copy_from_slice(&self.time_reference.to_le_bytes());
        }
        if self.version != current.version {
            out[346..348].copy_from_slice(&self.version.to_le_bytes());
        }
        if self.umid != current.umid {
            out[348..412].copy_from_slice(&self.umid);
        }
        if self.loudness_value != current.loudness_value {
            out[412..414].copy_from_slice(&self.loudness_value.to_le_bytes());
        }
        if self.loudness_range != current.loudness_range {
            out[414..416].copy_from_slice(&self.loudness_range.to_le_bytes());
        }
        if self.max_true_peak_level != current.max_true_peak_level {
            out[416..418].copy_from_slice(&self.max_true_peak_level.to_le_bytes());
        }
        if self.max_momentary_loudness != current.max_momentary_loudness {
            out[418..420].copy_from_slice(&self.max_momentary_loudness.to_le_bytes());
        }
        if self.max_short_term_loudness != current.max_short_term_loudness {
            out[420..422].copy_from_slice(&self.max_short_term_loudness.to_le_bytes());
        }
        if self.coding_history != current.coding_history {
            out.truncate(BEXT_HEADER_LEN);
            out.extend_from_slice(self.coding_history.as_bytes());
        }
        out
    }
}

/// The iXML fields a recorder writes beside the `bext` slate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IxmlMetadata {
    /// `<PROJECT>`, the production name.
    pub project: Option<String>,
    /// `<SCENE>`, the scene or location identifier.
    pub scene: Option<String>,
    /// `<TAKE>`, the take number as written.
    pub take: Option<String>,
    /// `<NOTE>`, the free-text note.
    pub note: Option<String>,
    /// `<CIRCLED>`, whether the recordist marked the take as a keeper.
    pub circled: Option<bool>,
    /// `<FILE_UID>`, the recorder's own unique file identifier.
    pub file_uid: Option<String>,
    /// `<TIMECODE_RATE>`, the timecode frame rate as written.
    pub timecode_rate: Option<String>,
    /// The chunk text exactly as it was read, so a rewrite keeps elements this crate
    /// does not model.
    pub raw: String,
}

impl IxmlMetadata {
    /// The chunk text with one element's text replaced, adding the element when absent.
    ///
    /// Everything outside the element is left byte for byte, which is what keeps a
    /// recorder's own elements alive across a rewrite.
    #[must_use]
    pub fn with_element(&self, tag: &str, value: &str) -> String {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        if let Some(start) = self.raw.find(&open) {
            let after = start + open.len();
            if let Some(end) = self.raw[after..].find(&close) {
                let mut out = String::with_capacity(self.raw.len() + value.len());
                out.push_str(&self.raw[..after]);
                out.push_str(value);
                out.push_str(&self.raw[after + end..]);
                return out;
            }
        }
        let element = format!("{open}{value}{close}");
        match self.raw.find("</BWFXML>") {
            Some(at) => {
                let mut out = String::with_capacity(self.raw.len() + element.len());
                out.push_str(&self.raw[..at]);
                out.push_str(&element);
                out.push_str(&self.raw[at..]);
                out
            }
            None => format!("{}{element}", self.raw),
        }
    }
}

/// One `LIST/INFO` entry, such as `INAM` for the title or `ICMT` for a comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoEntry {
    /// The four-byte entry identifier.
    pub id: [u8; 4],
    /// The entry text, trimmed of its NUL padding.
    pub text: String,
}

/// One `cue ` point, which a recorder writes where a take starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuePoint {
    /// The cue identifier, unique within the chunk.
    pub id: u32,
    /// The cue's position in play order.
    pub position: u32,
    /// The `data` chunk the cue refers to.
    pub data_chunk_id: [u8; 4],
    /// The byte offset of the chunk the cue refers to.
    pub chunk_start: u32,
    /// The byte offset of the block within that chunk.
    pub block_start: u32,
    /// The sample offset within the block.
    pub sample_offset: u32,
}

/// One loop in a `smpl` chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleLoop {
    /// The `cue ` point the loop starts at.
    pub cue_point_id: u32,
    /// The loop type, zero for a forward loop.
    pub kind: u32,
    /// The first sample of the loop.
    pub start: u32,
    /// The last sample of the loop.
    pub end: u32,
    /// The fractional sample position, in 1/2^32 samples.
    pub fraction: u32,
    /// How many times to repeat, zero meaning forever.
    pub play_count: u32,
}

/// The `smpl` chunk, which a sampler reads for its root note and loops.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SampleMetadata {
    /// The MIDI manufacturer identifier.
    pub manufacturer: u32,
    /// The manufacturer's product identifier.
    pub product: u32,
    /// The sample period in nanoseconds.
    pub sample_period: u32,
    /// The MIDI note the sample is pitched at.
    pub unity_note: u32,
    /// The pitch fraction in 1/2^32 semitones.
    pub pitch_fraction: u32,
    /// The SMPTE format the offset is expressed in.
    pub smpte_format: u32,
    /// The SMPTE offset.
    pub smpte_offset: u32,
    /// The loops the chunk declares.
    pub loops: Vec<SampleLoop>,
}

/// One chunk as it appears in the file, in file order.
///
/// The payload is located rather than copied: a decode already holds the whole file, and a
/// second copy of every `data` chunk would double peak memory on a field recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// The four-byte chunk identifier.
    pub id: [u8; 4],
    /// Byte offset of the payload within the file.
    pub offset: usize,
    /// Payload length in bytes, excluding the pad byte an odd length implies.
    pub len: usize,
}

impl Chunk {
    /// The payload bytes, or an empty slice when the range falls outside `bytes`.
    #[must_use]
    pub fn payload<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        let end = self.offset.saturating_add(self.len).min(bytes.len());
        let start = self.offset.min(end);
        &bytes[start..end]
    }
}

/// One entry of the `ds64` per-chunk size table.
///
/// A chunk whose 32-bit size field is `u32::MAX` takes its real size from here, which is how
/// an RF64 file carries a `data` chunk past 4 GB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds64Entry {
    /// The four-byte chunk identifier.
    pub id: [u8; 4],
    /// The chunk's 64-bit size in bytes.
    pub size: u64,
}

/// The 64-bit sizes an RF64 file keeps in its `ds64` chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ds64Info {
    /// The container size the 32-bit RIFF field cannot hold.
    pub riff_size: u64,
    /// The total size of every `data` chunk's payload.
    pub data_size: u64,
    /// The sample count across every `data` chunk.
    pub sample_count: u64,
    /// The sizes of the other chunks whose 32-bit field is `u32::MAX`, in file order.
    pub table: Vec<Ds64Entry>,
}

impl Ds64Info {
    /// Read the chunk body, ignoring any table entry the body is too short to hold.
    fn parse(body: &[u8]) -> Result<Self, AudioError> {
        if body.len() < 24 {
            return Err(AudioError::Truncated {
                chunk: "ds64",
                claimed: 24,
                available: body.len() as u64,
            });
        }
        let declared = le_u32(body, 24) as usize;
        let available = body.len().saturating_sub(28) / 12;
        let table = (0..declared.min(available))
            .map(|position| {
                let at = 28 + position * 12;
                Ds64Entry {
                    id: [body[at], body[at + 1], body[at + 2], body[at + 3]],
                    size: le_u64(body, at + 4),
                }
            })
            .collect();
        Ok(Self {
            riff_size: le_u64(body, 0),
            data_size: le_u64(body, 8),
            sample_count: le_u64(body, 16),
            table,
        })
    }
}

/// The container header of a WAV, BWF or RF64 file, read without its audio payload.
///
/// This is what makes a recording past the [`MAX_DECODE_BYTES`] limit inspectable: the chunk
/// table, the `ds64` sizes and the `data` extent come from the first few kilobytes, so a
/// 40 GB take costs the same to describe as a one-second one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavHeader {
    /// Every chunk before the first `data` chunk, in file order.
    pub chunks: Vec<Chunk>,
    /// The 64-bit sizes an RF64 file declares.
    pub ds64: Option<Ds64Info>,
    /// Byte offset of the first `data` payload within the file.
    pub data_offset: u64,
    /// Length of the first `data` payload in bytes.
    pub data_len: u64,
    /// The file's length in bytes.
    pub file_len: u64,
}

/// One take inside a polywav or an iXML take list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeInfo {
    /// The take's position in the file, from zero.
    pub index: u16,
    /// The take name from iXML, when the file carries one.
    pub name: Option<String>,
    /// The first channel the take occupies, from zero.
    pub first_channel: u16,
    /// How many channels the take occupies.
    pub channels: u16,
    /// The take's first frame within the file's timeline.
    pub sample_offset: u64,
    /// The take's length in frames.
    pub sample_length: u64,
}

/// A decoded file: the samples plus whatever BWF metadata it carried.
#[derive(Debug, Clone, PartialEq)]
pub struct WavFile {
    /// The decoded samples.
    pub audio: AudioBuffer,
    /// The container width in bits from the `fmt ` chunk.
    pub bits_per_sample: Option<u16>,
    /// The `bext` fields, when the file has a readable chunk.
    pub bwf: Option<BwfMetadata>,
    /// The iXML fields, when the file has a readable chunk.
    pub ixml: Option<IxmlMetadata>,
    /// The `LIST/INFO` entries, in file order.
    pub info: Vec<InfoEntry>,
    /// The `cue ` points, in file order.
    pub cues: Vec<CuePoint>,
    /// The `smpl` fields, when the file has a readable chunk.
    pub smpl: Option<SampleMetadata>,
    /// Every chunk in the file, in order, including ones this crate does not model.
    pub chunks: Vec<Chunk>,
    /// The channel arrangement the `fmt ` chunk declares.
    pub layout: ChannelLayout,
    /// One entry per take, empty for a single-take file with no take list.
    pub takes: Vec<TakeInfo>,
}

impl WavFile {
    /// Whether the file holds more than one take, which is what makes it a polywav.
    #[must_use]
    pub fn is_polywav(&self) -> bool {
        self.takes.len() > 1
    }
}

/// Decode a WAV, BWF, RF64 or polywav file from memory.
///
/// A file with more than one `data` chunk is a polywav: each chunk carries one take's channels,
/// the channel count in `fmt ` is the total, and the takes are reported in [`WavFile::takes`].
/// An iXML take list names those takes, and in a single-chunk file it defines them.
///
/// # Errors
///
/// Returns [`AudioError::NotRiff`] or [`AudioError::NotWave`] for a foreign container,
/// [`AudioError::MissingChunk`] when `fmt ` or `data` is absent,
/// [`AudioError::Truncated`] when a chunk overruns the file,
/// [`AudioError::PolywavChannelMismatch`] when the `data` chunks cannot split the channel count
/// into whole takes, and the format and shape variants of [`AudioError`] for a file this
/// decoder cannot represent.
pub fn parse(bytes: &[u8]) -> Result<WavFile, AudioError> {
    let chunks = chunk_list(bytes)?;
    let is_rf64 = bytes.starts_with(b"RF64");

    let mut format: Option<Format> = None;
    let mut data_chunks: Vec<&[u8]> = Vec::new();
    let mut bwf: Option<BwfMetadata> = None;
    let mut ixml: Option<IxmlMetadata> = None;
    let mut ixml_body: Option<&[u8]> = None;
    let mut info: Vec<InfoEntry> = Vec::new();
    let mut cues: Vec<CuePoint> = Vec::new();
    let mut smpl: Option<SampleMetadata> = None;
    let mut ds64: Option<Ds64Info> = None;

    for chunk in &chunks {
        let body = chunk.payload(bytes);
        match &chunk.id {
            b"ds64" => ds64 = Some(Ds64Info::parse(body)?),
            b"fmt " => format = Some(Format::parse(body)?),
            b"bext" => bwf = Some(parse_bext(body)),
            b"iXML" => {
                ixml_body = Some(body);
                ixml = Some(parse_ixml(body));
            }
            b"LIST" => info.extend(parse_list_info(body)),
            b"cue " => cues = parse_cues(body),
            b"smpl" => smpl = Some(parse_smpl(body)),
            b"data" => data_chunks.push(body),
            _ => {}
        }
    }

    if is_rf64 && ds64.is_none() {
        return Err(AudioError::Rf64WithoutDs64);
    }
    let format = format.ok_or(AudioError::MissingChunk("fmt "))?;
    let Some(first) = data_chunks.first().copied() else {
        return Err(AudioError::MissingChunk("data"));
    };

    let take_list = ixml_body.map(parse_ixml_takes).unwrap_or_default();
    let (audio, takes) = if data_chunks.len() > 1 {
        decode_polywav(&format, &data_chunks, &take_list)?
    } else {
        let audio = format.decode(first)?;
        let takes = take_list_takes(&take_list, audio.frames());
        (audio, takes)
    };

    Ok(WavFile {
        audio,
        bits_per_sample: Some(format.bits),
        bwf,
        ixml,
        info,
        cues,
        smpl,
        chunks,
        layout: format.layout(),
        takes,
    })
}

/// List every chunk in a RIFF or RF64 container, in file order, without decoding audio.
///
/// This is the walker [`parse`] and the metadata writer share: a rewrite needs the chunk
/// table and the payload offsets, and decoding a gigabyte of samples to move a `bext`
/// field would be both slower and a new way to fail.
///
/// # Errors
///
/// Returns [`AudioError::NotRiff`] or [`AudioError::NotWave`] for a foreign container,
/// [`AudioError::Truncated`] when a chunk overruns the file, and
/// [`AudioError::Rf64WithoutDs64`] when an RF64 file needs a 64-bit size it never declared.
pub fn chunk_list(bytes: &[u8]) -> Result<Vec<Chunk>, AudioError> {
    let mut reader = Reader::new(bytes);
    let magic = reader.take_array::<4>("RIFF")?;
    let is_rf64 = match &magic {
        b"RIFF" => false,
        b"RF64" => true,
        other => return Err(AudioError::NotRiff(*other)),
    };
    let _riff_size = reader.u32("RIFF")?;
    let form = reader.take_array::<4>("WAVE")?;
    if &form != b"WAVE" {
        return Err(AudioError::NotWave(form));
    }

    let mut chunks = Vec::new();
    let mut ds64: Option<Ds64Info> = None;
    while reader.remaining() >= 8 {
        let id = reader.take_array::<4>("chunk")?;
        let declared = reader.u32("chunk")?;
        let len = if is_rf64 && declared == u32::MAX {
            let size = ds64.as_ref().ok_or(AudioError::Rf64WithoutDs64)?.data_size;
            usize::try_from(size).unwrap_or(usize::MAX)
        } else {
            usize::try_from(declared).unwrap_or(usize::MAX)
        };
        let offset = reader.position;
        let body = reader.chunk_body(chunk_name(&id), len)?;
        if &id == b"ds64" {
            ds64 = Some(Ds64Info::parse(body)?);
        }
        chunks.push(Chunk {
            id,
            offset,
            len: body.len(),
        });
    }
    Ok(chunks)
}

/// The name a chunk is reported under in an error, so a truncated `data` chunk still says
/// `data` rather than `chunk`.
fn chunk_name(id: &[u8; 4]) -> &'static str {
    match id {
        b"fmt " => "fmt ",
        b"data" => "data",
        b"bext" => "bext",
        b"iXML" => "iXML",
        b"ds64" => "ds64",
        b"LIST" => "LIST",
        b"cue " => "cue ",
        b"smpl" => "smpl",
        _ => "chunk",
    }
}

/// Decode a WAV, BWF or RF64 file from disk.
///
/// The file is read into memory, so one larger than [`MAX_DECODE_BYTES`] is refused rather
/// than exhausting memory. [`read_header`] describes a take that large without loading it.
///
/// # Errors
///
/// Returns [`AudioError::Io`] when the file cannot be read,
/// [`AudioError::FileTooLarge`] when it is past the decode limit, and everything [`parse`]
/// returns.
pub fn decode_file(path: &Path) -> Result<WavFile, AudioError> {
    let bytes = read_bounded(path)?;
    parse(&bytes)
}

/// Read the container header of a WAV, BWF or RF64 file without its audio payload.
///
/// The walk stops at the first `data` chunk, so the cost is the size of the metadata chunks
/// rather than the size of the take. A chunk before `data` larger than
/// [`MAX_HEADER_CHUNK_BYTES`] is refused rather than loaded.
///
/// # Errors
///
/// Returns [`AudioError::Io`] when the file cannot be opened or read,
/// [`AudioError::NotRiff`] or [`AudioError::NotWave`] for a foreign container,
/// [`AudioError::Truncated`] when the header ends inside a chunk,
/// [`AudioError::Rf64WithoutDs64`] when an RF64 file needs a 64-bit size it never declared,
/// [`AudioError::OversizedChunk`] for a metadata chunk past the header limit, and
/// [`AudioError::MissingChunk`] when the file has no `data` chunk.
pub fn read_header(path: impl AsRef<Path>) -> Result<WavHeader, AudioError> {
    let path = path.as_ref();
    let mut file = std::fs::File::open(path).map_err(|source| AudioError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let file_len = file
        .metadata()
        .map_err(|source| AudioError::Io {
            path: path.display().to_string(),
            source,
        })?
        .len();
    read_header_from(&mut file, file_len, path)
}

/// Walk the chunks before the first `data` chunk of an open container.
fn read_header_from<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    path: &Path,
) -> Result<WavHeader, AudioError> {
    let mut magic = [0_u8; 4];
    read_field(reader, &mut magic, "RIFF", file_len, path)?;
    let is_rf64 = match &magic {
        b"RIFF" => false,
        b"RF64" => true,
        other => return Err(AudioError::NotRiff(*other)),
    };
    let mut riff_size = [0_u8; 4];
    read_field(
        reader,
        &mut riff_size,
        "RIFF",
        file_len.saturating_sub(4),
        path,
    )?;
    let mut form = [0_u8; 4];
    read_field(reader, &mut form, "WAVE", file_len.saturating_sub(8), path)?;
    if &form != b"WAVE" {
        return Err(AudioError::NotWave(form));
    }

    let mut position = 12_u64;
    let mut chunks = Vec::new();
    let mut ds64: Option<Ds64Info> = None;
    while file_len.saturating_sub(position) >= 8 {
        let mut header = [0_u8; 8];
        read_field(
            reader,
            &mut header,
            "chunk",
            file_len.saturating_sub(position),
            path,
        )?;
        let id = [header[0], header[1], header[2], header[3]];
        let declared = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let offset = position + 8;
        let len = if is_rf64 && declared == u32::MAX {
            ds64.as_ref().ok_or(AudioError::Rf64WithoutDs64)?.data_size
        } else {
            u64::from(declared)
        };
        if &id == b"data" {
            return Ok(WavHeader {
                chunks,
                ds64,
                data_offset: offset,
                data_len: len,
                file_len,
            });
        }
        let name = chunk_name(&id);
        if len > MAX_HEADER_CHUNK_BYTES {
            return Err(AudioError::OversizedChunk {
                chunk: name,
                size: len,
                limit: MAX_HEADER_CHUNK_BYTES,
            });
        }
        let mut body = vec![0_u8; len as usize];
        read_field(
            reader,
            &mut body,
            name,
            file_len.saturating_sub(offset),
            path,
        )?;
        if &id == b"ds64" {
            ds64 = Some(Ds64Info::parse(&body)?);
        }
        chunks.push(Chunk {
            id,
            offset: usize::try_from(offset).unwrap_or(usize::MAX),
            len: body.len(),
        });
        position = offset + len + len % 2;
        reader
            .seek(SeekFrom::Start(position))
            .map_err(|source| AudioError::Io {
                path: path.display().to_string(),
                source,
            })?;
    }
    Err(AudioError::MissingChunk("data"))
}

/// Read a fixed-size field, reporting a short read as a truncated chunk.
fn read_field<R: Read>(
    reader: &mut R,
    buf: &mut [u8],
    chunk: &'static str,
    available: u64,
    path: &Path,
) -> Result<(), AudioError> {
    reader
        .read_exact(buf)
        .map_err(|source| match source.kind() {
            std::io::ErrorKind::UnexpectedEof => AudioError::Truncated {
                chunk,
                claimed: buf.len() as u64,
                available,
            },
            _ => AudioError::Io {
                path: path.display().to_string(),
                source,
            },
        })
}

/// Read a file into memory, refusing one larger than [`MAX_DECODE_BYTES`].
pub(crate) fn read_bounded(path: &Path) -> Result<Vec<u8>, AudioError> {
    let size = std::fs::metadata(path)
        .map_err(|source| AudioError::Io {
            path: path.display().to_string(),
            source,
        })?
        .len();
    if size > MAX_DECODE_BYTES {
        return Err(AudioError::FileTooLarge {
            path: path.display().to_string(),
            size,
            limit: MAX_DECODE_BYTES,
        });
    }
    std::fs::read(path).map_err(|source| AudioError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// The `fmt ` chunk, reduced to what decoding needs.
#[derive(Debug, Clone, Copy)]
struct Format {
    tag: u16,
    channels: u16,
    sample_rate: u32,
    bits: u16,
    mask: Option<u32>,
}

impl Format {
    fn parse(body: &[u8]) -> Result<Self, AudioError> {
        if body.len() < 16 {
            return Err(AudioError::Truncated {
                chunk: "fmt ",
                claimed: 16,
                available: body.len() as u64,
            });
        }
        let declared = u16::from_le_bytes([body[0], body[1]]);
        let channels = u16::from_le_bytes([body[2], body[3]]);
        let sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
        let bits = u16::from_le_bytes([body[14], body[15]]);

        // An extensible header repeats the real format tag in the first two bytes of the
        // sub-format GUID at offset 24.
        let tag = if declared == FORMAT_EXTENSIBLE && body.len() >= 26 {
            u16::from_le_bytes([body[24], body[25]])
        } else {
            declared
        };
        // The channel mask sits between the bit depth and the sub-format, and a zero mask
        // means the writer did not specify an arrangement rather than naming an empty one.
        let mask = if declared == FORMAT_EXTENSIBLE && body.len() >= 24 {
            let mask = u32::from_le_bytes([body[20], body[21], body[22], body[23]]);
            (mask != 0).then_some(mask)
        } else {
            None
        };

        if channels == 0 {
            return Err(AudioError::NoChannels);
        }
        if sample_rate == 0 {
            return Err(AudioError::NoSampleRate);
        }
        Ok(Self {
            tag,
            channels,
            sample_rate,
            bits,
            mask,
        })
    }

    /// The arrangement the mask names, falling back to the one the channel count implies.
    fn layout(&self) -> ChannelLayout {
        self.mask
            .and_then(ChannelLayout::from_mask)
            .unwrap_or_else(|| ChannelLayout::from_channels(self.channels))
    }

    fn bytes_per_sample(&self) -> Result<usize, AudioError> {
        match (self.tag, self.bits) {
            (FORMAT_PCM, 8 | 16 | 24 | 32) => Ok(usize::from(self.bits / 8)),
            (FORMAT_FLOAT, 32 | 64) => Ok(usize::from(self.bits / 8)),
            (FORMAT_PCM | FORMAT_FLOAT, bits) => Err(AudioError::UnsupportedBitDepth {
                format: self.tag,
                bits,
            }),
            (tag, _) => Err(AudioError::UnsupportedFormat(tag)),
        }
    }

    fn decode(&self, data: &[u8]) -> Result<AudioBuffer, AudioError> {
        self.decode_channels(data, self.channels)
    }

    /// Decode a chunk that carries `channels` of the file's channels, which is what one
    /// `data` chunk of a polywav holds.
    fn decode_channels(&self, data: &[u8], channels: u16) -> Result<AudioBuffer, AudioError> {
        if channels == 0 {
            return Err(AudioError::NoChannels);
        }
        let width = self.bytes_per_sample()?;
        let frame_bytes = width * usize::from(channels);
        // A trailing partial frame is padding, not audio; dropping it keeps the buffer
        // rectangular without inventing samples.
        let frames = data.len() / frame_bytes;
        let mut samples = Vec::with_capacity(frames * usize::from(channels));

        for frame in data.chunks_exact(frame_bytes).take(frames) {
            for sample in frame.chunks_exact(width) {
                samples.push(decode_sample(self.tag, self.bits, sample));
            }
        }

        AudioBuffer::new(self.sample_rate, channels, samples)
    }
}

/// Scale one little-endian sample to `f32` in `[-1.0, 1.0)`.
fn decode_sample(tag: u16, bits: u16, bytes: &[u8]) -> f32 {
    match (tag, bits) {
        (FORMAT_PCM, 8) => (f32::from(bytes[0]) - 128.0) / 128.0,
        (FORMAT_PCM, 16) => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0,
        (FORMAT_PCM, 24) => {
            let raw = i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8;
            raw as f32 / 8_388_608.0
        }
        (FORMAT_PCM, 32) => {
            let raw = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            raw as f32 / 2_147_483_648.0
        }
        (FORMAT_FLOAT, 32) => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        (FORMAT_FLOAT, 64) => f64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]) as f32,
        _ => 0.0,
    }
}

/// Read the `bext` fields, trimming the NUL and space padding recorders leave behind.
fn parse_bext(body: &[u8]) -> BwfMetadata {
    let field = |range: std::ops::Range<usize>| -> String {
        let end = range.end.min(body.len());
        let start = range.start.min(end);
        body.get(start..end)
            .map(|bytes| {
                String::from_utf8_lossy(bytes)
                    .trim_end_matches(['\0', ' '])
                    .to_string()
            })
            .unwrap_or_default()
    };

    let mut umid = [0_u8; 64];
    if body.len() >= 412 {
        umid.copy_from_slice(&body[348..412]);
    }

    BwfMetadata {
        description: field(0..256),
        originator: field(256..288),
        originator_reference: field(288..320),
        origination_date: field(320..330),
        origination_time: field(330..338),
        time_reference: if body.len() >= BEXT_MIN_LEN {
            le_u64(body, 338)
        } else {
            0
        },
        version: le_u16(body, 346),
        umid,
        loudness_value: le_i16(body, 412),
        loudness_range: le_i16(body, 414),
        max_true_peak_level: le_i16(body, 416),
        max_momentary_loudness: le_i16(body, 418),
        max_short_term_loudness: le_i16(body, 420),
        coding_history: if body.len() > BEXT_HEADER_LEN {
            String::from_utf8_lossy(&body[BEXT_HEADER_LEN..])
                .trim_end_matches(['\0', ' '])
                .to_string()
        } else {
            String::new()
        },
    }
}

/// Read the iXML fields this crate models, keeping the chunk text for a rewrite.
fn parse_ixml(body: &[u8]) -> IxmlMetadata {
    let raw = String::from_utf8_lossy(body).into_owned();
    let scalars = without_take_list(&raw);
    IxmlMetadata {
        project: tag_text(&scalars, "PROJECT").map(str::to_string),
        scene: tag_text(&scalars, "SCENE").map(str::to_string),
        take: tag_text(&scalars, "TAKE").map(str::to_string),
        note: tag_text(&scalars, "NOTE").map(str::to_string),
        circled: tag_text(&scalars, "CIRCLED").map(|value| value.eq_ignore_ascii_case("true")),
        file_uid: tag_text(&scalars, "FILE_UID").map(str::to_string),
        timecode_rate: tag_text(&scalars, "TIMECODE_RATE").map(str::to_string),
        raw,
    }
}

/// The chunk text with the take list removed, so a `<TAKE>` element inside it is not read
/// as the scene's take number.
fn without_take_list(raw: &str) -> String {
    let Some(start) = raw.find("<TAKE_LIST>") else {
        return raw.to_string();
    };
    let Some(end) = raw[start..].find("</TAKE_LIST>") else {
        return raw[..start].to_string();
    };
    let mut out = String::with_capacity(raw.len());
    out.push_str(&raw[..start]);
    out.push_str(&raw[start + end + "</TAKE_LIST>".len()..]);
    out
}

/// Read the entries of a `LIST` chunk whose form type is `INFO`.
///
/// Any other `LIST` form, such as the `adtl` labels a DAW writes, is left to the raw chunk
/// table rather than guessed at here.
fn parse_list_info(body: &[u8]) -> Vec<InfoEntry> {
    if body.len() < 4 || &body[0..4] != b"INFO" {
        return Vec::new();
    }
    let mut entries = Vec::new();
    let mut rest = &body[4..];
    while rest.len() >= 8 {
        let id = [rest[0], rest[1], rest[2], rest[3]];
        let size = le_u32(rest, 4) as usize;
        let end = 8_usize.saturating_add(size);
        if end > rest.len() {
            break;
        }
        entries.push(InfoEntry {
            id,
            text: String::from_utf8_lossy(&rest[8..end])
                .trim_end_matches(['\0', ' '])
                .to_string(),
        });
        rest = &rest[(end + size % 2).min(rest.len())..];
    }
    entries
}

/// Read the `cue ` points, ignoring any entry the chunk is too short to hold.
fn parse_cues(body: &[u8]) -> Vec<CuePoint> {
    let declared = le_u32(body, 0) as usize;
    let available = body.len().saturating_sub(4) / CUE_ENTRY_LEN;
    (0..declared.min(available))
        .map(|position| {
            let entry = &body[4 + position * CUE_ENTRY_LEN..4 + (position + 1) * CUE_ENTRY_LEN];
            CuePoint {
                id: le_u32(entry, 0),
                position: le_u32(entry, 4),
                data_chunk_id: [entry[8], entry[9], entry[10], entry[11]],
                chunk_start: le_u32(entry, 12),
                block_start: le_u32(entry, 16),
                sample_offset: le_u32(entry, 20),
            }
        })
        .collect()
}

/// Read the `smpl` chunk, ignoring any loop the chunk is too short to hold.
fn parse_smpl(body: &[u8]) -> SampleMetadata {
    let declared = le_u32(body, 28) as usize;
    let available = body.len().saturating_sub(SMPL_HEADER_LEN) / SAMPLE_LOOP_LEN;
    let loops = (0..declared.min(available))
        .map(|position| {
            let at = SMPL_HEADER_LEN + position * SAMPLE_LOOP_LEN;
            let entry = &body[at..at + SAMPLE_LOOP_LEN];
            SampleLoop {
                cue_point_id: le_u32(entry, 0),
                kind: le_u32(entry, 4),
                start: le_u32(entry, 8),
                end: le_u32(entry, 12),
                fraction: le_u32(entry, 16),
                play_count: le_u32(entry, 20),
            }
        })
        .collect();
    SampleMetadata {
        manufacturer: le_u32(body, 0),
        product: le_u32(body, 4),
        sample_period: le_u32(body, 8),
        unity_note: le_u32(body, 12),
        pitch_fraction: le_u32(body, 16),
        smpte_format: le_u32(body, 20),
        smpte_offset: le_u32(body, 24),
        loops,
    }
}

/// Read a little-endian `u16` at `at`, or zero when the body is too short to hold it.
fn le_u16(body: &[u8], at: usize) -> u16 {
    body.get(at..at + 2)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(0, u16::from_le_bytes)
}

/// Read a little-endian `i16` at `at`, or zero when the body is too short to hold it.
fn le_i16(body: &[u8], at: usize) -> i16 {
    body.get(at..at + 2)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(0, i16::from_le_bytes)
}

/// Read a little-endian `u32` at `at`, or zero when the body is too short to hold it.
fn le_u32(body: &[u8], at: usize) -> u32 {
    body.get(at..at + 4)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

/// Read a little-endian `u64` at `at`, or zero when the body is too short to hold it.
fn le_u64(body: &[u8], at: usize) -> u64 {
    body.get(at..at + 8)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

/// Copy text into a fixed-width field, truncating on a character boundary and leaving the
/// rest NUL.
fn write_field(dest: &mut [u8], text: &str) {
    let mut end = text.len().min(dest.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    dest[..end].copy_from_slice(&text.as_bytes()[..end]);
    dest[end..].fill(0);
}

/// Decode a file whose channels are split across several `data` chunks.
///
/// Each chunk carries one take's channels, interleaved within the chunk. The chunks are
/// decoded separately and re-interleaved into the file's full channel count; a chunk shorter
/// than the others ends the file, so the result is as long as the shortest take.
fn decode_polywav(
    format: &Format,
    chunks: &[&[u8]],
    take_list: &[IxmlTake],
) -> Result<(AudioBuffer, Vec<TakeInfo>), AudioError> {
    let mismatch = || AudioError::PolywavChannelMismatch {
        channels: format.channels,
        data_chunks: chunks.len(),
    };
    let count = u16::try_from(chunks.len()).map_err(|_| mismatch())?;
    if count == 0 || !format.channels.is_multiple_of(count) || format.channels / count == 0 {
        return Err(mismatch());
    }
    let per_chunk = format.channels / count;
    let decoded = chunks
        .iter()
        .map(|chunk| format.decode_channels(chunk, per_chunk))
        .collect::<Result<Vec<_>, _>>()?;

    let frames = decoded.iter().map(AudioBuffer::frames).min().unwrap_or(0);
    let stride = usize::from(per_chunk);
    let mut samples = Vec::with_capacity(frames * usize::from(format.channels));
    for frame in 0..frames {
        for buffer in &decoded {
            samples.extend_from_slice(&buffer.samples()[frame * stride..(frame + 1) * stride]);
        }
    }
    let audio = AudioBuffer::new(format.sample_rate, format.channels, samples)?;

    let takes = decoded
        .iter()
        .enumerate()
        .map(|(position, buffer)| TakeInfo {
            index: position as u16,
            name: take_list.get(position).and_then(|take| take.name.clone()),
            first_channel: position as u16 * per_chunk,
            channels: per_chunk,
            sample_offset: 0,
            sample_length: buffer.frames() as u64,
        })
        .collect();
    Ok((audio, takes))
}

/// Build takes from an iXML take list in a file with a single `data` chunk.
///
/// A take names one channel unless the file also splits its channels across several `data`
/// chunks, and its sample range comes from `<START>` and `<END>` when the writer recorded them.
fn take_list_takes(take_list: &[IxmlTake], frames: usize) -> Vec<TakeInfo> {
    take_list
        .iter()
        .enumerate()
        .map(|(position, take)| {
            let first_channel = take
                .channel_index
                .map_or(position as u16, |index| index.saturating_sub(1));
            let sample_offset = take.start.unwrap_or(0);
            let sample_length = take
                .end
                .map_or(frames as u64, |end| end.saturating_sub(sample_offset));
            TakeInfo {
                index: position as u16,
                name: take.name.clone(),
                first_channel,
                channels: 1,
                sample_offset,
                sample_length,
            }
        })
        .collect()
}

/// One `<TAKE>` element from an iXML take list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct IxmlTake {
    name: Option<String>,
    channel_index: Option<u16>,
    start: Option<u64>,
    end: Option<u64>,
}

/// Read the `<TAKE>` elements of an iXML chunk.
///
/// Only the take list is read, not general XML: a recorder writes a flat list of `<TAKE>`
/// elements, and this crate carries no XML dependency for one chunk.
fn parse_ixml_takes(body: &[u8]) -> Vec<IxmlTake> {
    let text = String::from_utf8_lossy(body);
    let mut takes = Vec::new();
    let mut rest = text.as_ref();
    while let Some(open) = rest.find("<TAKE>") {
        let after = &rest[open + "<TAKE>".len()..];
        let Some(close) = after.find("</TAKE>") else {
            break;
        };
        let block = &after[..close];
        takes.push(IxmlTake {
            name: tag_text(block, "NAME").map(str::to_string),
            channel_index: tag_text(block, "CHANNEL_INDEX").and_then(|value| value.parse().ok()),
            start: tag_text(block, "START").and_then(|value| value.parse().ok()),
            end: tag_text(block, "END").and_then(|value| value.parse().ok()),
        });
        rest = &after[close + "</TAKE>".len()..];
    }
    takes
}

/// The trimmed text of the first `<tag>` element in `block`.
fn tag_text<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let rest = &block[start..];
    let end = rest.find(&close)?;
    Some(rest[..end].trim())
}

/// A bounds-checked cursor over the file.
struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.position)
    }

    fn take_array<const N: usize>(&mut self, chunk: &'static str) -> Result<[u8; N], AudioError> {
        let slice = self.take(chunk, N)?;
        let mut out = [0_u8; N];
        out.copy_from_slice(slice);
        Ok(out)
    }

    fn u32(&mut self, chunk: &'static str) -> Result<u32, AudioError> {
        Ok(u32::from_le_bytes(self.take_array::<4>(chunk)?))
    }

    fn take(&mut self, chunk: &'static str, len: usize) -> Result<&'a [u8], AudioError> {
        if self.remaining() < len {
            return Err(AudioError::Truncated {
                chunk,
                claimed: len as u64,
                available: self.remaining() as u64,
            });
        }
        let slice = &self.bytes[self.position..self.position + len];
        self.position += len;
        Ok(slice)
    }

    /// Take a chunk body and step over the pad byte an odd length implies.
    fn chunk_body(&mut self, chunk: &'static str, len: usize) -> Result<&'a [u8], AudioError> {
        let body = self.take(chunk, len)?;
        if len % 2 == 1 && self.remaining() > 0 {
            self.position += 1;
        }
        Ok(body)
    }
}

/// Encode a buffer as 16-bit PCM WAVE, the interchange format Whisper reads.
///
/// Samples are clamped to `[-1.0, 1.0]` first, so a float file that peaks above full scale
/// is limited rather than wrapped to the opposite polarity.
#[must_use]
pub fn encode_pcm16(buffer: &AudioBuffer) -> Vec<u8> {
    let channels = buffer.channels();
    let block_align = channels * 2;
    let data_len = buffer.samples().len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);

    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&FORMAT_PCM.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&buffer.sample_rate().to_le_bytes());
    out.extend_from_slice(&(buffer.sample_rate() * u32::from(block_align)).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());

    for sample in buffer.samples() {
        let scaled = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        out.extend_from_slice(&scaled.to_le_bytes());
    }

    out
}

/// Write a buffer as 16-bit PCM WAVE.
///
/// # Errors
///
/// Returns [`AudioError::Io`] when the file cannot be written.
pub fn write_pcm16(path: &Path, buffer: &AudioBuffer) -> Result<(), AudioError> {
    std::fs::write(path, encode_pcm16(buffer)).map_err(|source| AudioError::Io {
        path: path.display().to_string(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Build a WAVE file with one `fmt ` and one `data` chunk.
    fn wav(tag: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&tag.to_le_bytes());
        fmt.extend_from_slice(&channels.to_le_bytes());
        fmt.extend_from_slice(&rate.to_le_bytes());
        let block_align = channels * bits / 8;
        fmt.extend_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
        fmt.extend_from_slice(&block_align.to_le_bytes());
        fmt.extend_from_slice(&bits.to_le_bytes());
        assemble(&[(*b"fmt ", fmt), (*b"data", data.to_vec())])
    }

    /// Wrap chunks in a RIFF container with correct sizes.
    fn assemble(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(b"WAVE");
        for (id, payload) in chunks {
            body.extend_from_slice(id);
            body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            body.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn bext(description: &str, time_reference: u64) -> Vec<u8> {
        let mut body = vec![0_u8; 602];
        body[..description.len()].copy_from_slice(description.as_bytes());
        body[256..256 + 4].copy_from_slice(b"Zoom");
        body[288..288 + 6].copy_from_slice(b"ROLL01");
        body[320..330].copy_from_slice(b"2026-11-14");
        body[330..338].copy_from_slice(b"09:41:00");
        body[338..346].copy_from_slice(&time_reference.to_le_bytes());
        body
    }

    /// A `fmt ` chunk body for integer PCM.
    fn fmt_body(channels: u16, rate: u32, bits: u16) -> Vec<u8> {
        let block_align = channels * bits / 8;
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&FORMAT_PCM.to_le_bytes());
        fmt.extend_from_slice(&channels.to_le_bytes());
        fmt.extend_from_slice(&rate.to_le_bytes());
        fmt.extend_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
        fmt.extend_from_slice(&block_align.to_le_bytes());
        fmt.extend_from_slice(&bits.to_le_bytes());
        fmt
    }

    /// A `fmt ` chunk body for `WAVE_FORMAT_EXTENSIBLE` with a channel mask.
    fn extensible_fmt_body(channels: u16, rate: u32, mask: u32) -> Vec<u8> {
        let block_align = channels * 2;
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&FORMAT_EXTENSIBLE.to_le_bytes());
        fmt.extend_from_slice(&channels.to_le_bytes());
        fmt.extend_from_slice(&rate.to_le_bytes());
        fmt.extend_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
        fmt.extend_from_slice(&block_align.to_le_bytes());
        fmt.extend_from_slice(&16_u16.to_le_bytes());
        fmt.extend_from_slice(&22_u16.to_le_bytes());
        fmt.extend_from_slice(&16_u16.to_le_bytes());
        fmt.extend_from_slice(&mask.to_le_bytes());
        fmt.extend_from_slice(&FORMAT_PCM.to_le_bytes());
        fmt.extend_from_slice(&[0_u8; 14]);
        fmt
    }

    #[test]
    fn a_polywav_reports_one_take_per_data_chunk() {
        let first = [0x00, 0x10, 0x00, 0x20, 0x00, 0x30, 0x00, 0x40].to_vec();
        let second = [0x00, 0x50, 0x00, 0x60, 0x00, 0x70, 0xFF, 0x7F].to_vec();
        let ixml = b"<BWFXML><TAKE_LIST><TAKE><NAME>Boom</NAME></TAKE>\
                     <TAKE><NAME>Lav</NAME></TAKE></TAKE_LIST></BWFXML>";

        let file = parse(&assemble(&[
            (*b"fmt ", fmt_body(8, 48_000, 16)),
            (*b"iXML", ixml.to_vec()),
            (*b"data", first),
            (*b"data", second),
        ]))
        .expect("decoded");

        assert_eq!(file.audio.channels(), 8);
        assert_eq!(file.audio.frames(), 1);
        let samples = file.audio.samples();
        assert!((samples[0] - 0.125).abs() < 1e-6);
        assert!((samples[4] - 0.625).abs() < 1e-6);
        assert!((samples[7] - 0.999_969_5).abs() < 1e-6);
        assert_eq!(file.layout, ChannelLayout::Surround71);
        assert!(file.is_polywav());
        assert_eq!(file.takes.len(), 2);
        assert_eq!(file.takes[0].index, 0);
        assert_eq!(file.takes[0].name.as_deref(), Some("Boom"));
        assert_eq!(file.takes[0].first_channel, 0);
        assert_eq!(file.takes[0].channels, 4);
        assert_eq!(file.takes[0].sample_offset, 0);
        assert_eq!(file.takes[0].sample_length, 1);
        assert_eq!(file.takes[1].index, 1);
        assert_eq!(file.takes[1].name.as_deref(), Some("Lav"));
        assert_eq!(file.takes[1].first_channel, 4);
        assert_eq!(file.takes[1].channels, 4);
    }

    #[test]
    fn a_polywav_without_an_ixml_take_list_reports_unnamed_takes() {
        let file = parse(&assemble(&[
            (*b"fmt ", fmt_body(8, 48_000, 16)),
            (*b"data", vec![0; 8]),
            (*b"data", vec![0; 8]),
        ]))
        .expect("decoded");

        assert_eq!(file.takes.len(), 2);
        assert!(file.takes.iter().all(|take| take.name.is_none()));
    }

    #[test]
    fn a_polywav_is_as_long_as_its_shortest_take() {
        let file = parse(&assemble(&[
            (*b"fmt ", fmt_body(8, 48_000, 16)),
            (*b"data", vec![0; 16]),
            (*b"data", vec![0; 8]),
        ]))
        .expect("decoded");

        assert_eq!(file.audio.frames(), 1);
        assert_eq!(file.takes[0].sample_length, 2);
        assert_eq!(file.takes[1].sample_length, 1);
    }

    #[test]
    fn a_polywav_whose_chunks_do_not_split_evenly_is_rejected() {
        let error = parse(&assemble(&[
            (*b"fmt ", fmt_body(8, 48_000, 16)),
            (*b"data", vec![0; 8]),
            (*b"data", vec![0; 8]),
            (*b"data", vec![0; 8]),
        ]))
        .expect_err("three chunks");

        assert!(
            matches!(
                error,
                AudioError::PolywavChannelMismatch {
                    channels: 8,
                    data_chunks: 3
                }
            ),
            "got {error:?}"
        );
    }

    #[test]
    fn an_ixml_take_list_names_takes_in_a_single_chunk_file() {
        let ixml = b"<BWFXML><TAKE_LIST>\
                     <TAKE><CHANNEL_INDEX>1</CHANNEL_INDEX><NAME>Boom</NAME>\
                     <START>0</START><END>1</END></TAKE>\
                     <TAKE><CHANNEL_INDEX>2</CHANNEL_INDEX><NAME>Lav</NAME></TAKE>\
                     </TAKE_LIST></BWFXML>";

        let file = parse(&assemble(&[
            (*b"fmt ", fmt_body(2, 48_000, 16)),
            (*b"iXML", ixml.to_vec()),
            (*b"data", vec![0; 8]),
        ]))
        .expect("decoded");

        assert_eq!(file.audio.frames(), 2);
        assert!(file.is_polywav());
        assert_eq!(file.takes.len(), 2);
        assert_eq!(file.takes[0].name.as_deref(), Some("Boom"));
        assert_eq!(file.takes[0].first_channel, 0);
        assert_eq!(file.takes[0].sample_offset, 0);
        assert_eq!(file.takes[0].sample_length, 1);
        assert_eq!(file.takes[1].name.as_deref(), Some("Lav"));
        assert_eq!(file.takes[1].first_channel, 1);
        assert_eq!(file.takes[1].sample_length, 2);
    }

    #[test]
    fn an_unterminated_take_element_is_ignored() {
        let takes = parse_ixml_takes(b"<TAKE_LIST><TAKE><NAME>Boom</NAME>");

        assert!(takes.is_empty());
    }

    #[test]
    fn a_take_without_a_name_element_has_no_name() {
        let takes = parse_ixml_takes(b"<TAKE><CHANNEL_INDEX>2</CHANNEL_INDEX></TAKE>");

        assert_eq!(takes.len(), 1);
        assert_eq!(takes[0].name, None);
        assert_eq!(takes[0].channel_index, Some(2));
    }

    #[test]
    fn a_tag_text_is_trimmed_and_absent_when_the_tag_is_missing() {
        assert_eq!(tag_text("<NAME> Boom </NAME>", "NAME"), Some("Boom"));
        assert_eq!(tag_text("<TAKE></TAKE>", "NAME"), None);
        assert_eq!(tag_text("<NAME>Boom</NAME>", "FUNCTION"), None);
    }

    #[test]
    fn a_channel_mask_names_the_layout() {
        let file = parse(&assemble(&[
            (*b"fmt ", extensible_fmt_body(6, 48_000, 0x3F)),
            (*b"data", vec![0; 12]),
        ]))
        .expect("decoded");

        assert_eq!(file.audio.channels(), 6);
        assert_eq!(file.layout, ChannelLayout::Surround51);
        assert_eq!(file.layout.name(), "5.1");
    }

    #[test]
    fn a_channel_count_names_the_layout_when_no_mask_is_present() {
        let file = parse(&assemble(&[
            (*b"fmt ", fmt_body(8, 48_000, 16)),
            (*b"data", vec![0; 16]),
        ]))
        .expect("decoded");

        assert_eq!(file.layout, ChannelLayout::Surround71);
        assert_eq!(file.layout.channels(), 8);
    }

    #[test]
    fn a_single_take_file_is_not_a_polywav() {
        let file = parse(&wav(FORMAT_PCM, 2, 48_000, 16, &[0; 4])).expect("decoded");

        assert!(!file.is_polywav());
        assert!(file.takes.is_empty());
        assert_eq!(file.layout, ChannelLayout::Stereo);
    }

    #[test]
    fn a_chunk_with_no_channels_is_rejected() {
        let format = Format::parse(&fmt_body(2, 48_000, 16)).expect("format");

        let error = format.decode_channels(&[], 0).expect_err("no channels");

        assert!(matches!(error, AudioError::NoChannels));
    }

    #[test]
    fn sixteen_bit_stereo_decodes_to_scaled_samples() {
        let data = [0x00, 0x00, 0xFF, 0x7F, 0x00, 0x80, 0x00, 0x40];

        let file = parse(&wav(FORMAT_PCM, 2, 48_000, 16, &data)).expect("decoded");

        assert_eq!(file.audio.sample_rate(), 48_000);
        assert_eq!(file.audio.channels(), 2);
        assert_eq!(file.audio.frames(), 2);
        let samples = file.audio.samples();
        assert!((samples[0] - 0.0).abs() < 1e-6);
        assert!((samples[1] - 0.999_969_5).abs() < 1e-6);
        assert!((samples[2] + 1.0).abs() < 1e-6);
        assert!((samples[3] - 0.5).abs() < 1e-6);
        assert_eq!(file.bwf, None);
    }

    #[test]
    fn the_fmt_chunk_reports_its_bit_depth() {
        let file = parse(&wav(FORMAT_PCM, 1, 48_000, 24, &[0, 0, 0])).expect("decoded");

        assert_eq!(file.bits_per_sample, Some(24));
    }

    #[test]
    fn eight_bit_pcm_is_unsigned_and_centred_on_128() {
        let data = [0_u8, 128, 255];

        let file = parse(&wav(FORMAT_PCM, 1, 8_000, 8, &data)).expect("decoded");

        assert_eq!(file.audio.samples(), &[-1.0, 0.0, 0.992_187_5]);
    }

    #[test]
    fn twenty_four_bit_pcm_sign_extends() {
        // -1 LSB, 0, +1 LSB, and half scale.
        let data = [
            0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x40,
        ];

        let file = parse(&wav(FORMAT_PCM, 1, 96_000, 24, &data)).expect("decoded");

        let samples = file.audio.samples();
        assert!((samples[0] + 1.0 / 8_388_608.0).abs() < 1e-9);
        assert_eq!(samples[1], 0.0);
        assert!((samples[2] - 1.0 / 8_388_608.0).abs() < 1e-9);
        assert!((samples[3] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn thirty_two_bit_pcm_scales_by_two_to_the_thirty_one() {
        let data = i32::MIN.to_le_bytes();

        let file = parse(&wav(FORMAT_PCM, 1, 48_000, 32, &data)).expect("decoded");

        assert_eq!(file.audio.samples(), &[-1.0]);
    }

    #[test]
    fn thirty_two_bit_float_passes_through() {
        let data = 0.25_f32.to_le_bytes();

        let file = parse(&wav(FORMAT_FLOAT, 1, 48_000, 32, &data)).expect("decoded");

        assert_eq!(file.audio.samples(), &[0.25]);
    }

    #[test]
    fn sixty_four_bit_float_narrows_to_thirty_two() {
        let data = (-0.5_f64).to_le_bytes();

        let file = parse(&wav(FORMAT_FLOAT, 1, 48_000, 64, &data)).expect("decoded");

        assert_eq!(file.audio.samples(), &[-0.5]);
    }

    #[test]
    fn an_extensible_header_reads_the_subformat_tag() {
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&FORMAT_EXTENSIBLE.to_le_bytes());
        fmt.extend_from_slice(&1_u16.to_le_bytes());
        fmt.extend_from_slice(&48_000_u32.to_le_bytes());
        fmt.extend_from_slice(&96_000_u32.to_le_bytes());
        fmt.extend_from_slice(&2_u16.to_le_bytes());
        fmt.extend_from_slice(&16_u16.to_le_bytes());
        fmt.extend_from_slice(&22_u16.to_le_bytes());
        fmt.extend_from_slice(&16_u16.to_le_bytes());
        fmt.extend_from_slice(&4_u32.to_le_bytes());
        fmt.extend_from_slice(&FORMAT_PCM.to_le_bytes());
        fmt.extend_from_slice(&[0_u8; 14]);
        let file = parse(&assemble(&[
            (*b"fmt ", fmt),
            (*b"data", 0x4000_i16.to_le_bytes().to_vec()),
        ]))
        .expect("decoded");

        assert_eq!(file.audio.channels(), 1);
        assert!((file.audio.samples()[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn an_odd_sized_chunk_is_padded_and_skipped() {
        let mut bytes = assemble(&[
            (*b"junk", vec![1, 2, 3]),
            (*b"fmt ", {
                let mut fmt = Vec::new();
                fmt.extend_from_slice(&FORMAT_PCM.to_le_bytes());
                fmt.extend_from_slice(&1_u16.to_le_bytes());
                fmt.extend_from_slice(&16_000_u32.to_le_bytes());
                fmt.extend_from_slice(&32_000_u32.to_le_bytes());
                fmt.extend_from_slice(&2_u16.to_le_bytes());
                fmt.extend_from_slice(&16_u16.to_le_bytes());
                fmt
            }),
            (*b"data", 0x2000_i16.to_le_bytes().to_vec()),
        ]);
        // The assembler already padded `junk`; assert the file still parses.
        bytes.truncate(bytes.len());
        let file = parse(&bytes).expect("decoded");

        assert_eq!(file.audio.frames(), 1);
    }

    #[test]
    fn a_bext_chunk_yields_the_slate_and_time_reference() {
        let bytes = assemble(&[
            (*b"fmt ", {
                let mut fmt = Vec::new();
                fmt.extend_from_slice(&FORMAT_PCM.to_le_bytes());
                fmt.extend_from_slice(&1_u16.to_le_bytes());
                fmt.extend_from_slice(&48_000_u32.to_le_bytes());
                fmt.extend_from_slice(&96_000_u32.to_le_bytes());
                fmt.extend_from_slice(&2_u16.to_le_bytes());
                fmt.extend_from_slice(&16_u16.to_le_bytes());
                fmt
            }),
            (*b"bext", bext("INT kitchen, door slam", 48_000)),
            (*b"data", 0_i16.to_le_bytes().to_vec()),
        ]);

        let file = parse(&bytes).expect("decoded");
        let bwf = file.bwf.expect("bext present");

        assert_eq!(bwf.description, "INT kitchen, door slam");
        assert_eq!(bwf.originator, "Zoom");
        assert_eq!(bwf.originator_reference, "ROLL01");
        assert_eq!(bwf.origination_date, "2026-11-14");
        assert_eq!(bwf.origination_time, "09:41:00");
        assert_eq!(bwf.time_reference, 48_000);
        assert!(!bwf.is_empty());
    }

    #[test]
    fn an_empty_bext_is_reported_as_empty() {
        let metadata = parse_bext(&[0_u8; 602]);

        assert!(metadata.is_empty());
        assert_eq!(metadata.time_reference, 0);
    }

    #[test]
    fn a_short_bext_still_parses_its_text_fields() {
        let metadata = parse_bext(b"take 3");

        assert_eq!(metadata.description, "take 3");
        assert_eq!(metadata.time_reference, 0);
    }

    #[test]
    fn an_rf64_file_reads_its_data_size_from_ds64() {
        let mut ds64 = Vec::new();
        ds64.extend_from_slice(&0_u64.to_le_bytes());
        ds64.extend_from_slice(&4_u64.to_le_bytes());
        ds64.extend_from_slice(&2_u64.to_le_bytes());
        ds64.extend_from_slice(&0_u32.to_le_bytes());

        let mut fmt = Vec::new();
        fmt.extend_from_slice(&FORMAT_PCM.to_le_bytes());
        fmt.extend_from_slice(&1_u16.to_le_bytes());
        fmt.extend_from_slice(&48_000_u32.to_le_bytes());
        fmt.extend_from_slice(&96_000_u32.to_le_bytes());
        fmt.extend_from_slice(&2_u16.to_le_bytes());
        fmt.extend_from_slice(&16_u16.to_le_bytes());

        let mut body = Vec::new();
        body.extend_from_slice(b"WAVE");
        for (id, payload) in [
            (*b"ds64", ds64),
            (*b"fmt ", fmt),
            (*b"data", vec![0x00, 0x20, 0x00, 0xE0]),
        ] {
            body.extend_from_slice(&id);
            let size = if &id == b"data" {
                u32::MAX
            } else {
                payload.len() as u32
            };
            body.extend_from_slice(&size.to_le_bytes());
            body.extend_from_slice(&payload);
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RF64");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(&body);

        let file = parse(&bytes).expect("decoded");

        assert_eq!(file.audio.frames(), 2);
        assert!((file.audio.samples()[0] - 0.25).abs() < 1e-6);
        assert!((file.audio.samples()[1] + 0.25).abs() < 1e-6);
    }

    #[test]
    fn an_rf64_file_without_ds64_is_rejected() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RF64");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");

        let error = parse(&bytes).expect_err("no ds64");

        assert!(matches!(error, AudioError::Rf64WithoutDs64));
    }

    #[test]
    fn a_foreign_container_is_rejected() {
        let error = parse(b"OggS\0\0\0\0").expect_err("not riff");

        assert!(matches!(error, AudioError::NotRiff(magic) if &magic == b"OggS"));
    }

    #[test]
    fn a_riff_container_that_is_not_wave_is_rejected() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(b"AVI ");

        let error = parse(&bytes).expect_err("not wave");

        assert!(matches!(error, AudioError::NotWave(form) if &form == b"AVI "));
    }

    #[test]
    fn a_file_without_fmt_is_rejected() {
        let bytes = assemble(&[(*b"data", vec![0, 0])]);

        let error = parse(&bytes).expect_err("no fmt");

        assert!(matches!(error, AudioError::MissingChunk("fmt ")));
    }

    #[test]
    fn a_file_without_data_is_rejected() {
        let bytes = assemble(&[(*b"fmt ", {
            let mut fmt = Vec::new();
            fmt.extend_from_slice(&FORMAT_PCM.to_le_bytes());
            fmt.extend_from_slice(&1_u16.to_le_bytes());
            fmt.extend_from_slice(&8_000_u32.to_le_bytes());
            fmt.extend_from_slice(&16_000_u32.to_le_bytes());
            fmt.extend_from_slice(&2_u16.to_le_bytes());
            fmt.extend_from_slice(&16_u16.to_le_bytes());
            fmt
        })]);

        let error = parse(&bytes).expect_err("no data");

        assert!(matches!(error, AudioError::MissingChunk("data")));
    }

    #[test]
    fn a_data_chunk_that_overruns_the_file_is_rejected() {
        let mut bytes = wav(FORMAT_PCM, 1, 8_000, 16, &[0, 0, 0, 0]);
        // Rewrite the data chunk size to claim more than the file holds.
        let data_size_at = bytes.len() - 4 - 4;
        bytes[data_size_at..data_size_at + 4].copy_from_slice(&9_999_u32.to_le_bytes());

        let error = parse(&bytes).expect_err("overrun");

        assert!(matches!(error, AudioError::Truncated { chunk: "data", .. }));
    }

    #[test]
    fn an_unsupported_format_tag_is_rejected() {
        let error = parse(&wav(0x0006, 1, 8_000, 8, &[0])).expect_err("alaw");

        assert!(matches!(error, AudioError::UnsupportedFormat(0x0006)));
    }

    #[test]
    fn an_unsupported_bit_depth_is_rejected() {
        let error = parse(&wav(FORMAT_PCM, 1, 8_000, 12, &[0, 0])).expect_err("12-bit");

        assert!(matches!(
            error,
            AudioError::UnsupportedBitDepth {
                format: FORMAT_PCM,
                bits: 12
            }
        ));
    }

    #[test]
    fn a_zero_channel_count_is_rejected() {
        let error = parse(&wav(FORMAT_PCM, 0, 8_000, 16, &[])).expect_err("no channels");

        assert!(matches!(error, AudioError::NoChannels));
    }

    #[test]
    fn a_zero_sample_rate_is_rejected() {
        let error = parse(&wav(FORMAT_PCM, 1, 0, 16, &[])).expect_err("no rate");

        assert!(matches!(error, AudioError::NoSampleRate));
    }

    #[test]
    fn a_trailing_partial_frame_is_dropped() {
        // Three bytes for a two-byte frame: one frame plus padding.
        let file = parse(&wav(FORMAT_PCM, 1, 8_000, 16, &[0x00, 0x20, 0xFF])).expect("decoded");

        assert_eq!(file.audio.frames(), 1);
    }

    #[test]
    fn an_empty_data_chunk_decodes_to_no_frames() {
        let file = parse(&wav(FORMAT_PCM, 1, 8_000, 16, &[])).expect("decoded");

        assert!(file.audio.is_empty());
    }

    #[test]
    fn decode_file_reads_from_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("take.wav");
        std::fs::write(&path, wav(FORMAT_PCM, 1, 16_000, 16, &[0x00, 0x20])).expect("written");

        let file = decode_file(&path).expect("decoded");

        assert_eq!(file.audio.sample_rate(), 16_000);
        assert_eq!(file.audio.frames(), 1);
    }

    #[test]
    fn decode_file_names_a_missing_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("absent.wav");

        let error = decode_file(&path).expect_err("missing");

        match error {
            AudioError::Io { path: reported, .. } => {
                assert!(reported.ends_with("absent.wav"), "got {reported}");
            }
            other => panic!("expected Io, got {other:?}"),
        }
    }

    #[test]
    fn a_truncated_header_is_rejected() {
        let error = parse(b"RIF").expect_err("short");

        assert!(matches!(error, AudioError::Truncated { chunk: "RIFF", .. }));
    }

    #[test]
    fn an_encoded_buffer_round_trips_through_the_parser() {
        let buffer = AudioBuffer::new(16_000, 1, vec![0.0, 0.5, -0.5, 0.25]).expect("buffer");

        let file = parse(&encode_pcm16(&buffer)).expect("decoded");

        assert_eq!(file.audio.sample_rate(), 16_000);
        assert_eq!(file.audio.channels(), 1);
        assert_eq!(file.audio.frames(), 4);
        for (decoded, original) in file.audio.samples().iter().zip(buffer.samples()) {
            assert!((decoded - original).abs() < 1e-4, "{decoded} vs {original}");
        }
    }

    #[test]
    fn an_encoded_header_declares_its_sizes() {
        let buffer = AudioBuffer::new(48_000, 2, vec![0.0; 8]).expect("buffer");

        let bytes = encode_pcm16(&buffer);

        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(
            u32::from_le_bytes(bytes[16..20].try_into().expect("size")),
            16
        );
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes(bytes[40..44].try_into().expect("size")),
            16
        );
        assert_eq!(bytes.len(), 44 + 16);
    }

    #[test]
    fn encoding_clamps_instead_of_wrapping() {
        let buffer = AudioBuffer::new(16_000, 1, vec![2.0, -2.0]).expect("buffer");

        let file = parse(&encode_pcm16(&buffer)).expect("decoded");

        assert!((file.audio.samples()[0] - 1.0).abs() < 1e-4);
        assert!((file.audio.samples()[1] + 1.0).abs() < 1e-4);
    }

    #[test]
    fn writing_a_buffer_produces_a_readable_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("prepared.wav");
        let buffer = AudioBuffer::new(16_000, 1, vec![0.1; 160]).expect("buffer");

        write_pcm16(&path, &buffer).expect("written");
        let file = decode_file(&path).expect("decoded");

        assert_eq!(file.audio.frames(), 160);
    }

    #[test]
    fn writing_to_a_missing_directory_names_the_path() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("absent").join("prepared.wav");
        let buffer = AudioBuffer::new(16_000, 1, vec![0.0]).expect("buffer");

        let error = write_pcm16(&path, &buffer).expect_err("missing directory");

        match error {
            AudioError::Io { path: reported, .. } => {
                assert!(reported.ends_with("prepared.wav"), "got {reported}");
            }
            other => panic!("expected Io, got {other:?}"),
        }
    }

    /// A `bext` body with every field this crate models filled in.
    fn full_bext() -> BwfMetadata {
        BwfMetadata {
            description: "EXT alley, bin lid".to_string(),
            originator: "Sound Devices".to_string(),
            originator_reference: "MIXPRE10_0001".to_string(),
            origination_date: "2026-12-01".to_string(),
            origination_time: "14:02:07".to_string(),
            time_reference: 86_400 * 48_000,
            version: 2,
            umid: [7; 64],
            loudness_value: -2_300,
            loudness_range: 640,
            max_true_peak_level: -120,
            max_momentary_loudness: -1_800,
            max_short_term_loudness: -1_950,
            coding_history: "A=PCM,F=48000,W=24,M=stereo\r\n".to_string(),
        }
    }

    #[test]
    fn a_bext_chunk_round_trips_through_its_writer() {
        let metadata = full_bext();

        let read = parse_bext(&metadata.to_bytes());

        assert_eq!(read, metadata);
    }

    #[test]
    fn a_written_bext_declares_its_fixed_header() {
        let bytes = BwfMetadata::default().to_bytes();

        assert_eq!(bytes.len(), BEXT_HEADER_LEN);
        assert!(bytes.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn a_written_coding_history_follows_the_fixed_header() {
        let bytes = full_bext().to_bytes();

        assert_eq!(
            &bytes[BEXT_HEADER_LEN..],
            b"A=PCM,F=48000,W=24,M=stereo\r\n"
        );
    }

    #[test]
    fn a_field_longer_than_its_width_is_truncated_on_a_character_boundary() {
        let mut dest = [0_u8; 3];

        write_field(&mut dest, "ab\u{00e9}");

        assert_eq!(&dest, b"ab\0");
    }

    #[test]
    fn a_field_shorter_than_its_width_leaves_the_rest_nul() {
        let mut dest = [0xFF_u8; 4];

        write_field(&mut dest, "ab");

        assert_eq!(&dest, b"ab\0\0");
    }

    #[test]
    fn a_full_bext_is_not_empty_and_a_default_one_is() {
        assert!(!full_bext().is_empty());
        assert!(BwfMetadata::default().is_empty());
    }

    #[test]
    fn a_bext_loudness_field_is_read_as_a_signed_value() {
        let metadata = parse_bext(&full_bext().to_bytes());

        assert_eq!(metadata.loudness_value, -2_300);
        assert_eq!(metadata.max_true_peak_level, -120);
        assert_eq!(metadata.umid, [7; 64]);
        assert_eq!(metadata.version, 2);
    }

    /// A `bext` body as a recorder writes it: space-padded text and a NUL-padded coding
    /// history.
    fn padded_bext() -> Vec<u8> {
        let mut body = full_bext().to_bytes();
        body[256..288].fill(b' ');
        body[256..256 + 13].copy_from_slice(b"Sound Devices");
        body.extend_from_slice(&[0_u8; 6]);
        body
    }

    #[test]
    fn a_rewrite_over_an_existing_bext_keeps_every_untouched_field_byte_for_byte() {
        let original = padded_bext();
        let mut changed = parse_bext(&original);
        changed.description = "INT alley, gate".to_string();

        let written = changed.to_bytes_over(&original);

        assert_eq!(&written[256..288], &original[256..288], "originator");
        assert_eq!(
            &written[288..320],
            &original[288..320],
            "originator reference"
        );
        assert_eq!(&written[320..330], &original[320..330], "origination date");
        assert_eq!(&written[330..338], &original[330..338], "origination time");
        assert_eq!(&written[338..346], &original[338..346], "time reference");
        assert_eq!(&written[346..348], &original[346..348], "version");
        assert_eq!(&written[348..412], &original[348..412], "umid");
        assert_eq!(&written[412..422], &original[412..422], "loudness");
        assert_eq!(&written[602..], &original[602..], "coding history");
        assert_eq!(written.len(), original.len());
    }

    #[test]
    fn a_rewrite_over_an_existing_bext_writes_the_changed_description() {
        let original = padded_bext();
        let mut changed = parse_bext(&original);
        changed.description = "INT alley, gate".to_string();

        let written = changed.to_bytes_over(&original);

        assert_ne!(&written[0..256], &original[0..256]);
        assert_eq!(parse_bext(&written).description, "INT alley, gate");
    }

    #[test]
    fn a_rewrite_over_an_unchanged_bext_returns_the_original_bytes() {
        let original = padded_bext();

        let written = parse_bext(&original).to_bytes_over(&original);

        assert_eq!(written, original);
    }

    #[test]
    fn a_changed_time_reference_is_written_over_its_own_range_only() {
        let original = padded_bext();
        let mut changed = parse_bext(&original);
        changed.time_reference = 12_345;

        let written = changed.to_bytes_over(&original);

        assert_eq!(&written[338..346], &12_345_u64.to_le_bytes());
        assert_eq!(&written[..338], &original[..338]);
        assert_eq!(&written[346..], &original[346..]);
    }

    #[test]
    fn a_changed_coding_history_replaces_the_tail() {
        let original = padded_bext();
        let mut changed = parse_bext(&original);
        changed.coding_history = "A=PCM,F=96000,W=24,M=stereo\r\n".to_string();

        let written = changed.to_bytes_over(&original);

        let history = b"A=PCM,F=96000,W=24,M=stereo\r\n";
        assert_eq!(&written[BEXT_HEADER_LEN..], history);
        assert_eq!(written.len(), BEXT_HEADER_LEN + history.len());
    }

    #[test]
    fn a_rewrite_over_a_short_bext_extends_it_to_the_fixed_header() {
        let original = b"take 3";
        let unchanged = parse_bext(original);

        let written = unchanged.to_bytes_over(original);

        assert_eq!(written.len(), BEXT_HEADER_LEN);
        assert_eq!(&written[..6], b"take 3");
        assert!(written[6..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn an_ixml_chunk_reports_its_scalar_fields() {
        let ixml = b"<BWFXML><PROJECT>Night Shift</PROJECT><SCENE>12A</SCENE>\
                     <TAKE>3</TAKE><NOTE>door only</NOTE><CIRCLED>TRUE</CIRCLED>\
                     <FILE_UID>ABC123</FILE_UID><TIMECODE_RATE>25</TIMECODE_RATE></BWFXML>";

        let metadata = parse_ixml(ixml);

        assert_eq!(metadata.project.as_deref(), Some("Night Shift"));
        assert_eq!(metadata.scene.as_deref(), Some("12A"));
        assert_eq!(metadata.take.as_deref(), Some("3"));
        assert_eq!(metadata.note.as_deref(), Some("door only"));
        assert_eq!(metadata.circled, Some(true));
        assert_eq!(metadata.file_uid.as_deref(), Some("ABC123"));
        assert_eq!(metadata.timecode_rate.as_deref(), Some("25"));
        assert_eq!(metadata.raw, String::from_utf8_lossy(ixml));
    }

    #[test]
    fn a_take_list_element_is_not_read_as_the_scene_take() {
        let ixml = b"<BWFXML><TAKE>7</TAKE><TAKE_LIST><TAKE><NAME>Boom</NAME></TAKE>\
                     </TAKE_LIST></BWFXML>";

        let metadata = parse_ixml(ixml);

        assert_eq!(metadata.take.as_deref(), Some("7"));
    }

    #[test]
    fn an_unterminated_take_list_is_dropped_from_the_scalar_fields() {
        let stripped = without_take_list("<BWFXML><SCENE>1</SCENE><TAKE_LIST><TAKE>");

        assert_eq!(stripped, "<BWFXML><SCENE>1</SCENE>");
    }

    #[test]
    fn a_chunk_without_a_take_list_is_returned_unchanged() {
        let raw = "<BWFXML><SCENE>1</SCENE></BWFXML>";

        assert_eq!(without_take_list(raw), raw);
    }

    #[test]
    fn a_circled_flag_that_is_not_true_is_false() {
        let metadata = parse_ixml(b"<BWFXML><CIRCLED>FALSE</CIRCLED></BWFXML>");

        assert_eq!(metadata.circled, Some(false));
    }

    #[test]
    fn with_element_replaces_an_existing_element_and_keeps_the_rest() {
        let metadata = parse_ixml(b"<BWFXML><SCENE>12A</SCENE><NOTE>x</NOTE></BWFXML>");

        let updated = metadata.with_element("SCENE", "14B");

        assert_eq!(updated, "<BWFXML><SCENE>14B</SCENE><NOTE>x</NOTE></BWFXML>");
    }

    #[test]
    fn with_element_adds_a_missing_element_before_the_root_close() {
        let metadata = parse_ixml(b"<BWFXML><SCENE>12A</SCENE></BWFXML>");

        let updated = metadata.with_element("NOTE", "door");

        assert_eq!(
            updated,
            "<BWFXML><SCENE>12A</SCENE><NOTE>door</NOTE></BWFXML>"
        );
    }

    #[test]
    fn with_element_appends_when_there_is_no_root_close() {
        let metadata = parse_ixml(b"<SCENE>12A</SCENE>");

        let updated = metadata.with_element("NOTE", "door");

        assert_eq!(updated, "<SCENE>12A</SCENE><NOTE>door</NOTE>");
    }

    #[test]
    fn with_element_appends_when_the_element_is_unterminated() {
        let metadata = parse_ixml(b"<BWFXML><SCENE>12A");

        let updated = metadata.with_element("SCENE", "14B");

        assert_eq!(updated, "<BWFXML><SCENE>12A<SCENE>14B</SCENE>");
    }

    #[test]
    fn a_list_info_chunk_reports_its_entries() {
        let mut body = Vec::from(*b"INFO");
        for (id, text) in [(*b"INAM", "Take 3"), (*b"ICMT", "door slam")] {
            body.extend_from_slice(&id);
            body.extend_from_slice(&(text.len() as u32).to_le_bytes());
            body.extend_from_slice(text.as_bytes());
            if text.len() % 2 == 1 {
                body.push(0);
            }
        }

        let entries = parse_list_info(&body);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, *b"INAM");
        assert_eq!(entries[0].text, "Take 3");
        assert_eq!(entries[1].id, *b"ICMT");
        assert_eq!(entries[1].text, "door slam");
    }

    #[test]
    fn a_list_chunk_with_another_form_type_is_not_read_as_info() {
        let mut body = Vec::from(*b"adtl");
        body.extend_from_slice(b"labl");
        body.extend_from_slice(&0_u32.to_le_bytes());

        assert!(parse_list_info(&body).is_empty());
    }

    #[test]
    fn a_list_chunk_shorter_than_its_form_type_is_not_read_as_info() {
        assert!(parse_list_info(b"IN").is_empty());
    }

    #[test]
    fn an_info_entry_that_overruns_the_chunk_is_ignored() {
        let mut body = Vec::from(*b"INFO");
        body.extend_from_slice(b"INAM");
        body.extend_from_slice(&99_u32.to_le_bytes());
        body.extend_from_slice(b"short");

        assert!(parse_list_info(&body).is_empty());
    }

    #[test]
    fn a_cue_chunk_reports_its_points() {
        let mut body = 1_u32.to_le_bytes().to_vec();
        body.extend_from_slice(&7_u32.to_le_bytes());
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(b"data");
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&48_000_u32.to_le_bytes());

        let cues = parse_cues(&body);

        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].id, 7);
        assert_eq!(cues[0].data_chunk_id, *b"data");
        assert_eq!(cues[0].sample_offset, 48_000);
    }

    #[test]
    fn a_cue_chunk_shorter_than_its_count_is_ignored() {
        let mut body = 4_u32.to_le_bytes().to_vec();
        body.extend_from_slice(&[0_u8; CUE_ENTRY_LEN]);

        assert_eq!(parse_cues(&body).len(), 1);
    }

    #[test]
    fn a_smpl_chunk_reports_its_loop() {
        let mut body = Vec::new();
        for value in [1_u32, 2, 20_833, 60, 0, 0, 0, 1, 0] {
            body.extend_from_slice(&value.to_le_bytes());
        }
        for value in [7_u32, 0, 0, 47_999, 0, 0] {
            body.extend_from_slice(&value.to_le_bytes());
        }

        let smpl = parse_smpl(&body);

        assert_eq!(smpl.manufacturer, 1);
        assert_eq!(smpl.unity_note, 60);
        assert_eq!(smpl.sample_period, 20_833);
        assert_eq!(smpl.loops.len(), 1);
        assert_eq!(smpl.loops[0].cue_point_id, 7);
        assert_eq!(smpl.loops[0].end, 47_999);
    }

    #[test]
    fn a_smpl_chunk_shorter_than_its_header_has_no_loops() {
        let smpl = parse_smpl(b"short");

        assert!(smpl.loops.is_empty());
        assert_eq!(smpl.unity_note, 0);
    }

    #[test]
    fn a_smpl_loop_that_overruns_the_chunk_is_ignored() {
        let mut body = Vec::new();
        for value in [0_u32, 0, 0, 0, 0, 0, 0, 9, 0] {
            body.extend_from_slice(&value.to_le_bytes());
        }

        assert!(parse_smpl(&body).loops.is_empty());
    }

    #[test]
    fn the_chunk_list_keeps_every_chunk_in_file_order() {
        let bytes = assemble(&[
            (*b"fmt ", fmt_body(1, 8_000, 16)),
            (*b"junk", vec![1, 2, 3]),
            (*b"data", vec![0, 0]),
        ]);

        let chunks = chunk_list(&bytes).expect("listed");

        let ids: Vec<[u8; 4]> = chunks.iter().map(|chunk| chunk.id).collect();
        assert_eq!(ids, vec![*b"fmt ", *b"junk", *b"data"]);
        assert_eq!(chunks[1].len, 3);
        assert_eq!(chunks[1].payload(&bytes), &[1, 2, 3]);
        assert_eq!(chunks[2].payload(&bytes), &[0, 0]);
    }

    #[test]
    fn the_chunk_list_offsets_point_at_the_payloads() {
        let bytes = assemble(&[(*b"fmt ", fmt_body(1, 8_000, 16)), (*b"data", vec![9, 9])]);

        let chunks = chunk_list(&bytes).expect("listed");

        for chunk in &chunks {
            assert_eq!(chunk.payload(&bytes).len(), chunk.len);
        }
        assert_eq!(chunks[1].payload(&bytes), &[9, 9]);
    }

    #[test]
    fn the_chunk_list_rejects_a_foreign_container() {
        let error = chunk_list(b"OggS\0\0\0\0").expect_err("not riff");

        assert!(matches!(error, AudioError::NotRiff(magic) if &magic == b"OggS"));
    }

    #[test]
    fn the_chunk_list_rejects_a_riff_container_that_is_not_wave() {
        let mut bytes = Vec::from(*b"RIFF");
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(b"AVI ");

        let error = chunk_list(&bytes).expect_err("not wave");

        assert!(matches!(error, AudioError::NotWave(form) if &form == b"AVI "));
    }

    #[test]
    fn the_chunk_list_names_a_truncated_data_chunk() {
        let mut bytes = assemble(&[(*b"fmt ", fmt_body(1, 8_000, 16)), (*b"data", vec![0, 0])]);
        let size_at = bytes.len() - 6;
        bytes[size_at..size_at + 4].copy_from_slice(&9_999_u32.to_le_bytes());

        let error = chunk_list(&bytes).expect_err("overrun");

        assert!(matches!(error, AudioError::Truncated { chunk: "data", .. }));
    }

    #[test]
    fn the_chunk_list_needs_ds64_for_an_rf64_data_size() {
        let mut bytes = Vec::from(*b"RF64");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());

        let error = chunk_list(&bytes).expect_err("no ds64");

        assert!(matches!(error, AudioError::Rf64WithoutDs64));
    }

    #[test]
    fn a_chunk_payload_outside_the_file_is_empty() {
        let chunk = Chunk {
            id: *b"junk",
            offset: 100,
            len: 4,
        };

        assert!(chunk.payload(&[0_u8; 8]).is_empty());
    }

    #[test]
    fn a_chunk_payload_is_clamped_to_the_file_end() {
        let chunk = Chunk {
            id: *b"junk",
            offset: 6,
            len: 8,
        };

        assert_eq!(chunk.payload(&[0_u8; 8]), &[0, 0]);
    }

    #[test]
    fn a_chunk_name_is_reported_for_every_known_chunk() {
        assert_eq!(chunk_name(b"fmt "), "fmt ");
        assert_eq!(chunk_name(b"data"), "data");
        assert_eq!(chunk_name(b"bext"), "bext");
        assert_eq!(chunk_name(b"iXML"), "iXML");
        assert_eq!(chunk_name(b"ds64"), "ds64");
        assert_eq!(chunk_name(b"LIST"), "LIST");
        assert_eq!(chunk_name(b"cue "), "cue ");
        assert_eq!(chunk_name(b"smpl"), "smpl");
        assert_eq!(chunk_name(b"junk"), "chunk");
    }

    #[test]
    fn a_little_endian_helper_returns_zero_when_the_body_is_short() {
        assert_eq!(le_u16(b"", 0), 0);
        assert_eq!(le_i16(b"\x01", 0), 0);
        assert_eq!(le_u32(b"\x01\x02", 0), 0);
        assert_eq!(le_u64(b"\x01\x02\x03", 0), 0);
        assert_eq!(le_u16(&0x1234_u16.to_le_bytes(), 0), 0x1234);
        assert_eq!(le_i16(&(-2_i16).to_le_bytes(), 0), -2);
        assert_eq!(le_u32(&0x1234_5678_u32.to_le_bytes(), 0), 0x1234_5678);
        assert_eq!(le_u64(&u64::MAX.to_le_bytes(), 0), u64::MAX);
    }

    #[test]
    fn a_parsed_file_reports_its_chunk_table() {
        let bytes = assemble(&[
            (*b"fmt ", fmt_body(1, 8_000, 16)),
            (*b"bext", bext("take 1", 0)),
            (*b"junk", vec![1]),
            (*b"data", vec![0, 0]),
        ]);

        let file = parse(&bytes).expect("decoded");

        let ids: Vec<[u8; 4]> = file.chunks.iter().map(|chunk| chunk.id).collect();
        assert_eq!(ids, vec![*b"fmt ", *b"bext", *b"junk", *b"data"]);
        assert!(file.ixml.is_none());
        assert!(file.info.is_empty());
        assert!(file.cues.is_empty());
        assert!(file.smpl.is_none());
    }

    #[test]
    fn a_parsed_file_reports_its_ixml_list_cue_and_smpl_chunks() {
        let mut info = Vec::from(*b"INFO");
        info.extend_from_slice(b"INAM");
        info.extend_from_slice(&4_u32.to_le_bytes());
        info.extend_from_slice(b"Take");

        let mut cue = 1_u32.to_le_bytes().to_vec();
        cue.extend_from_slice(&1_u32.to_le_bytes());
        cue.extend_from_slice(&0_u32.to_le_bytes());
        cue.extend_from_slice(b"data");
        cue.extend_from_slice(&[0_u8; 12]);

        let mut smpl = Vec::new();
        for value in [0_u32, 0, 0, 60, 0, 0, 0, 0, 0] {
            smpl.extend_from_slice(&value.to_le_bytes());
        }

        let bytes = assemble(&[
            (*b"fmt ", fmt_body(1, 8_000, 16)),
            (*b"iXML", b"<BWFXML><SCENE>12A</SCENE></BWFXML>".to_vec()),
            (*b"LIST", info),
            (*b"cue ", cue),
            (*b"smpl", smpl),
            (*b"data", vec![0, 0]),
        ]);

        let file = parse(&bytes).expect("decoded");

        assert_eq!(file.ixml.expect("ixml").scene.as_deref(), Some("12A"));
        assert_eq!(file.info.len(), 1);
        assert_eq!(file.info[0].text, "Take");
        assert_eq!(file.cues.len(), 1);
        assert_eq!(file.smpl.expect("smpl").unity_note, 60);
    }

    /// A `ds64` body with the given sizes and per-chunk table.
    fn ds64_body(
        riff_size: u64,
        data_size: u64,
        sample_count: u64,
        table: &[([u8; 4], u64)],
    ) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&riff_size.to_le_bytes());
        body.extend_from_slice(&data_size.to_le_bytes());
        body.extend_from_slice(&sample_count.to_le_bytes());
        body.extend_from_slice(&(table.len() as u32).to_le_bytes());
        for (id, size) in table {
            body.extend_from_slice(id);
            body.extend_from_slice(&size.to_le_bytes());
        }
        body
    }

    /// A reader that counts the bytes it hands out, so a test can prove a payload was skipped.
    struct CountingReader<R> {
        inner: R,
        read: u64,
    }

    impl<R: Read> Read for CountingReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let read = self.inner.read(buf)?;
            self.read += read as u64;
            Ok(read)
        }
    }

    impl<R: Seek> Seek for CountingReader<R> {
        fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(from)
        }
    }

    #[test]
    fn a_ds64_chunk_reports_its_four_sizes_and_table() {
        let body = ds64_body(9_000, 8_000, 4_000, &[(*b"junk", 7_000)]);

        let info = Ds64Info::parse(&body).expect("parsed");

        assert_eq!(info.riff_size, 9_000);
        assert_eq!(info.data_size, 8_000);
        assert_eq!(info.sample_count, 4_000);
        assert_eq!(
            info.table,
            vec![Ds64Entry {
                id: *b"junk",
                size: 7_000
            }]
        );
    }

    #[test]
    fn a_short_ds64_chunk_is_rejected() {
        let error = Ds64Info::parse(&[0_u8; 23]).expect_err("short");

        assert!(matches!(
            error,
            AudioError::Truncated {
                chunk: "ds64",
                claimed: 24,
                available: 23
            }
        ));
    }

    #[test]
    fn a_ds64_table_entry_past_the_body_is_ignored() {
        let mut body = ds64_body(0, 0, 0, &[(*b"junk", 1)]);
        body[24..28].copy_from_slice(&3_u32.to_le_bytes());

        let info = Ds64Info::parse(&body).expect("parsed");

        assert_eq!(info.table.len(), 1);
    }

    #[test]
    fn a_header_read_stops_at_the_data_chunk() {
        let bytes = assemble(&[
            (*b"fmt ", fmt_body(1, 8_000, 16)),
            (*b"bext", bext("take 1", 0)),
            (*b"data", vec![0, 0, 0, 0]),
            (*b"junk", vec![1, 2]),
        ]);
        let mut reader = std::io::Cursor::new(bytes.clone());

        let header = read_header_from(&mut reader, bytes.len() as u64, Path::new("take.wav"))
            .expect("header");

        let ids: Vec<[u8; 4]> = header.chunks.iter().map(|chunk| chunk.id).collect();
        assert_eq!(ids, vec![*b"fmt ", *b"bext"]);
        assert_eq!(header.data_len, 4);
        assert_eq!(header.data_offset + 4 + 10, bytes.len() as u64);
        assert_eq!(header.file_len, bytes.len() as u64);
        assert!(header.ds64.is_none());
    }

    #[test]
    fn a_header_read_needs_a_data_chunk() {
        let bytes = assemble(&[(*b"fmt ", fmt_body(1, 8_000, 16))]);
        let mut reader = std::io::Cursor::new(bytes.clone());

        let error = read_header_from(&mut reader, bytes.len() as u64, Path::new("take.wav"))
            .expect_err("no data");

        assert!(matches!(error, AudioError::MissingChunk("data")));
    }

    #[test]
    fn a_header_read_rejects_a_foreign_container() {
        let mut reader = std::io::Cursor::new(b"OggS\0\0\0\0".to_vec());

        let error = read_header_from(&mut reader, 8, Path::new("take.ogg")).expect_err("not riff");

        assert!(matches!(error, AudioError::NotRiff(magic) if &magic == b"OggS"));
    }

    #[test]
    fn a_header_read_rejects_a_non_wave_form() {
        let mut bytes = Vec::from(*b"RIFF");
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(b"AVI ");
        let mut reader = std::io::Cursor::new(bytes.clone());

        let error = read_header_from(&mut reader, bytes.len() as u64, Path::new("take.avi"))
            .expect_err("not wave");

        assert!(matches!(error, AudioError::NotWave(form) if &form == b"AVI "));
    }

    #[test]
    fn a_header_read_rejects_an_oversized_header_chunk() {
        let mut bytes = Vec::from(*b"RIFF");
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"iXML");
        bytes.extend_from_slice(&(MAX_HEADER_CHUNK_BYTES as u32 + 1).to_le_bytes());
        let mut reader = std::io::Cursor::new(bytes.clone());

        let error = read_header_from(&mut reader, bytes.len() as u64, Path::new("take.wav"))
            .expect_err("oversized");

        assert!(matches!(
            error,
            AudioError::OversizedChunk {
                chunk: "iXML",
                size,
                limit: MAX_HEADER_CHUNK_BYTES
            } if size == MAX_HEADER_CHUNK_BYTES + 1
        ));
    }

    #[test]
    fn a_header_read_rejects_rf64_without_ds64() {
        let mut bytes = Vec::from(*b"RF64");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        let mut reader = std::io::Cursor::new(bytes.clone());

        let error = read_header_from(&mut reader, bytes.len() as u64, Path::new("take.rf64"))
            .expect_err("no ds64");

        assert!(matches!(error, AudioError::Rf64WithoutDs64));
    }

    #[test]
    fn a_header_read_reports_a_truncated_chunk_header() {
        let mut bytes = Vec::from(*b"RIFF");
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fm");
        let mut reader = std::io::Cursor::new(bytes);

        let error = read_header_from(&mut reader, 64, Path::new("take.wav")).expect_err("short");

        assert!(matches!(
            error,
            AudioError::Truncated {
                chunk: "chunk",
                claimed: 8,
                available: 52
            }
        ));
    }

    #[test]
    fn a_header_read_from_disk_reports_the_data_chunk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("take.wav");
        let bytes = assemble(&[(*b"fmt ", fmt_body(1, 8_000, 16)), (*b"data", vec![0, 0])]);
        std::fs::write(&path, &bytes).expect("written");

        let header = read_header(&path).expect("header");

        assert_eq!(header.data_len, 2);
        assert_eq!(header.file_len, bytes.len() as u64);
    }

    #[test]
    fn a_missing_file_is_an_io_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("absent.wav");

        let error = read_header(&path).expect_err("missing");

        assert!(matches!(error, AudioError::Io { .. }));
    }

    #[test]
    fn a_four_gigabyte_rf64_header_parses_without_its_payload() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("take.rf64");
        let data_len = 4 * 1024 * 1024 * 1024_u64;
        let ds64 = ds64_body(data_len + 64, data_len, data_len / 3, &[]);
        let fmt = fmt_body(1, 48_000, 24);

        let mut header = Vec::from(*b"RF64");
        header.extend_from_slice(&u32::MAX.to_le_bytes());
        header.extend_from_slice(b"WAVE");
        header.extend_from_slice(b"ds64");
        header.extend_from_slice(&(ds64.len() as u32).to_le_bytes());
        header.extend_from_slice(&ds64);
        header.extend_from_slice(b"fmt ");
        header.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        header.extend_from_slice(&fmt);
        header.extend_from_slice(b"data");
        header.extend_from_slice(&u32::MAX.to_le_bytes());
        let data_offset = header.len() as u64;

        let mut file = std::fs::File::create(&path).expect("created");
        file.write_all(&header).expect("header");
        file.set_len(data_offset + data_len).expect("sparse length");
        drop(file);

        let described = read_header(&path).expect("header");

        assert_eq!(described.file_len, data_offset + data_len);
        assert_eq!(described.data_offset, data_offset);
        assert_eq!(described.data_len, data_len);
        let ds64 = described.ds64.expect("ds64");
        assert_eq!(ds64.data_size, data_len);
        assert_eq!(ds64.sample_count, data_len / 3);
        assert_eq!(described.chunks.len(), 2);

        let mut counting = CountingReader {
            inner: std::fs::File::open(&path).expect("opened"),
            read: 0,
        };
        let again = read_header_from(&mut counting, data_offset + data_len, &path).expect("header");

        assert_eq!(again.data_len, data_len);
        assert!(
            counting.read < 4096,
            "read {} bytes of a {} byte file",
            counting.read,
            again.file_len
        );
    }

    #[test]
    fn a_file_over_the_decode_limit_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("huge.wav");
        let file = std::fs::File::create(&path).expect("created");
        file.set_len(MAX_DECODE_BYTES + 1).expect("sparse length");
        drop(file);

        let error = decode_file(&path).expect_err("over the limit");

        assert!(matches!(
            error,
            AudioError::FileTooLarge { size, limit, .. }
                if size == MAX_DECODE_BYTES + 1 && limit == MAX_DECODE_BYTES
        ));
    }

    #[test]
    fn a_file_under_the_decode_limit_is_read() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("small.wav");
        std::fs::write(&path, b"RIFF").expect("written");

        assert_eq!(read_bounded(&path).expect("read"), b"RIFF");
    }

    #[test]
    fn a_bounded_read_of_a_missing_file_is_an_io_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let error = read_bounded(&dir.path().join("absent.wav")).expect_err("missing");

        assert!(matches!(error, AudioError::Io { .. }));
    }
}
