---
type: added
---

`slate-audio` now reads the whole metadata side of a Broadcast Wave file. `BwfMetadata` carries
the full `bext` chunk — description, originator, originator reference, origination date and time,
the sample-accurate time reference, the version, the 64-byte UMID, the five loudness fields and the
coding history — and `BwfMetadata::to_bytes` writes it back. A new `IxmlMetadata` reports the iXML
project, scene, take, note, circled flag, file UID and timecode rate while keeping the chunk text
so a rewrite preserves elements this crate does not model, and `IxmlMetadata::with_element`
replaces one element in that text. `LIST/INFO` entries, `cue ` points and the `smpl` root note and
loops are parsed too.

Every chunk is retained in file order in `WavFile::chunks`, including ones nothing reads, and
`chunk_list` exposes the same table without decoding audio, so a metadata edit never has to load
the samples.

`slate-tagger` gains `rewrite`, which replaces the `bext` and `iXML` chunks of a WAVE file and
leaves every other chunk, including the audio payload, byte for byte as it was. It writes to a
hidden temporary file in the same directory, flushes it, then renames it over the original, so a
crash leaves either the old take or the new one. An RF64 file is refused with
`UnsupportedContainer` rather than silently downgraded to a 32-bit RIFF size.
