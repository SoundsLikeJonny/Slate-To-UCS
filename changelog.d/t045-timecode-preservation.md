---
type: added
---

`BwfMetadata::to_bytes_over` serialises a `bext` chunk over the bytes already in the file, so a
field whose value did not change keeps its original bytes, padding included, and
`slate_tagger::rewrite` uses it for an existing chunk. A rewrite that only moves the slate now
leaves the time reference, the origination date and time, the originator, the originator
reference, the UMID, the loudness values and the coding history byte-identical to what the
recorder wrote, instead of normalising space-padded text and dropping the NUL padding after the
coding history. Byte-level tests cover each of those ranges, the iXML `<SPEED>`,
`<TIMECODE_RATE>`, `<TIMECODE_FLAG>`, `<BWF_ORIGINATION_DATE>` and `<BWF_ORIGINATION_TIME>`
elements across a scene or note edit, and a SHA-256 comparison proving a rename leaves the file
contents untouched.
