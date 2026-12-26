---
type: added
---

`slate-audio` gains an optional ffmpeg fallback behind the `ffmpeg-sidecar` Cargo feature, off by
default. With the feature off nothing changes and no ffmpeg is needed. With it on, a container the
built-in decoders do not recognise is handed to ffmpeg and the WAVE it writes back is decoded, so a
`.m4a`, `.caf` or `.w64` take opens without a second tool. The binary is named by `SLATE_FFMPEG` or
looked up as `ffmpeg` on `PATH`; a missing binary is an error naming both rather than a panic or a
silent fallback. An unrecognised container now reports its extension and lists the containers the
build reads, so the message says what to convert to.
