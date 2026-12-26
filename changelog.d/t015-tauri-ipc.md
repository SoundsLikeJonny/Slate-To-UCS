---
type: added
---

`slate-shell` now scans a folder for the review queue. `scan_folder` walks a folder with
`slate_audio::scan` and returns a `ScanReply` of the audio files, the skipped paths with a stable
reason identifier and the directories it could not list, so the queue shows what a scan left out
instead of silently returning fewer files. A path that is not valid UTF-8 serialises as its lossy
text rather than failing the whole reply.

`slate_audio::SkipReason` gains `kind()`, the stable lower-snake-case identifier the UI matches on,
matching `slate_tagger::SkipReason::kind()`.

`slate-shell` now probes an audio file from its container header. `probe_file` reads the first
64 KiB, decides the container with `slate_audio::detect` and returns a `ProbeReply` of the format,
sample rate, channel count, layout, bit depth and duration, so a large take costs the same as a
small one. A container whose header does not carry those parameters is refused with
`ShellError::ProbeUnsupported` instead of being decoded.

The Tauri shell exposes `scan_folder` and `probe_file` to the front end, `ipcFetch` routes `POST
/scan` and `POST /probe` to them, and `schema.ts` validates both replies. The window's capability
grants `dialog:allow-open` so the folder and file pickers work, and grants no filesystem or shell
permission.
