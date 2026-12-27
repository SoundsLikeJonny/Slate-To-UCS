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
64 KiB to decide the container with `slate_audio::detect`, then walks the chunk table and reads the
`fmt ` body by offset, so a `fmt ` chunk past the 64 KiB window still probes. It returns a
`ProbeReply` of the format, sample rate, channel count, layout, bit depth and duration, so a large
take costs the same as a small one. The duration is clamped to the bytes the file actually holds, so
a `data` chunk that declares `0xFFFFFFFF` reports the real length instead of about six hours.
`duration_seconds` is `null` when the `fmt ` chunk declares a zero byte rate. A container whose
header does not carry those parameters is refused with `ShellError::ProbeUnsupported` instead of
being decoded.

The Tauri shell exposes `scan_folder` and `probe_file` to the front end, `ipcFetch` routes `POST
/scan` and `POST /probe` to them, and `schema.ts` validates both replies. A rejected command keeps
its shell kind, so `probe_unsupported` and `audio` reach the UI instead of a false transport
failure. The window's capability grants `dialog:allow-open` so the folder and file pickers can be
added, and grants no filesystem or shell permission.

The shell now exposes the read-only engine commands. `pick_folder` and `pick_file` open the system
dialog and return the chosen path, or `null` when the recordist cancels, which is not an error.
`parse`, `taxonomy_search` and `taxonomy_entry` call `slate_engine::Client` through
`slate_shell::parse_slates`, `taxonomy_search` and `taxonomy_entry`, so the endpoint and the token
stay in Rust and never cross the IPC boundary. `ipcFetch` routes `POST /parse`, `GET
/taxonomy/search`, `GET /taxonomy/{cat_id}`, `POST /pick/folder` and `POST /pick/file`, and
`PickReplySchema` validates a picker reply. `ShellError` gains an `Engine` variant whose `kind()` is
the engine's own, so `unauthorised`, `status` and `request_too_large` reach the UI unchanged.

The shell's lockfile change is not confined to new packages. `tauri-plugin-dialog = "2"` resolves to
2.9.0 and moves `tauri` from 2.12.5 to 2.13.1, which re-resolves `tauri-utils` 2.11.1, `tao` 0.38.0,
`wry` 0.58.2, `gtk` 0.19.0 and `rfd` 0.18.0, drops 20 crates the older tree carried and collapses
29 duplicate entries. The resolved tree needs Rust 1.97, because `cargo-platform` 0.3.5 declares
that version and it is the highest in the graph, so the crate's `rust-version` moves from 1.89 to
1.97.

`apps/desktop/src/lib/schema.ts` now carries the contract's 18 `SlateFields` fields.
`SlateFieldsSchema` requires `raw_text` and `description`, and `slate_engine::SlateFields` marks
both `#[serde(default)]`. `TaxonomyEntrySchema` carries `cat_id`, `category`, `subcategory` and
`cat_short` with an optional `explanation`. `sample_rate` refuses a negative value, because the
engine's `Option<u32>` refuses it. Before this, `EngineClient.parse`, `searchTaxonomy` and
`taxonomyEntry` rejected every real reply, and a prediction carrying a slate failed too.

The shell now exposes transcription, rename and export. `transcribe` runs whisper over a prepared
WAV in the OS temporary directory and returns a `Transcript` of timed segments, `rename_plan`,
`rename_apply` and `rename_undo` wrap `slate_tagger`'s plan, apply and undo, and `export_write`
writes the CSV or JSONL the front end rendered to the path the save dialog returned. `ipcFetch`
routes `POST /transcribe`, `POST /rename/plan`, `POST /rename/apply`, `POST /rename/undo` and
`POST /export` to them, and `schema.ts` validates every reply through `TranscriptSchema`,
`RenamePlanReplySchema`, `RenameApplyReplySchema`, `RenameUndoReplySchema` and `ExportReplySchema`.
A reply that does not match reaches the UI as a `schema` failure rather than as a blank panel. A
`requests` value that is not a list of `{from, to}` string pairs is refused with 400, because the
shell's `Vec<RenameRequestInput>` would otherwise fail deserialisation as a transport error.

`ipcFetch` answers 400 instead of throwing for a malformed `%` escape in `GET /taxonomy/{cat_id}`.
It answers 400 for a `POST /parse` or `POST /predict` body whose `texts` is absent, empty, not a
list of strings, or holds a blank text. An empty or whitespace-only `limit` on
`GET /taxonomy/search` now takes the default of 20 instead of becoming 0. The picker routes
validate their reply through `PickReplySchema`, so a reply that is not a path reaches the UI as a
`schema` failure rather than as a cancelled dialog.
