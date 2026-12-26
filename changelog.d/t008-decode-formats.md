---
type: added
---

`slate-audio` decodes FLAC, MP3, OGG Vorbis and ADTS AAC through `symphonia` 0.6, behind a new
`decode` dispatch that reads the magic bytes first and the extension second. `decode` and
`decode_path` return a `DecodedFile` carrying the samples, a `SourceInfo` (format, sample rate,
channels, bit depth where the decoder reports one, and duration) and any `bext` metadata a WAVE
file carried. Five new `AudioError` variants name what went wrong: `CorruptStream`,
`UnsupportedCodec`, `TruncatedStream`, `FormatMismatch` when the header and the extension disagree,
and `UnknownContainer` when neither names a container this crate reads. `WavFile` now reports the
`fmt ` chunk's bit depth. The fixtures are 0.25 s synthetic 440 Hz sines at 48 kHz mono, 26 KB in
total, plus an Opus-in-OGG negative fixture for the unsupported-codec path.
