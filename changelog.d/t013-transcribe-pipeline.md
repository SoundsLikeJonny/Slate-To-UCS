---
type: added
---

`slate transcribe` now runs the whole path in one place: the folder is scanned for audio, each
container is decoded, folded to mono and resampled to 16 kHz, whisper turns the prepared WAV into
a transcript, and the transcript carries word timings. `slate transcribe --batch <dir> --json`
walks a folder recursively and prints one JSON object per file on stdout, with progress on stderr
and exit code 3 when any file failed or the run was cancelled.

The new `slate-cli` pipeline reports every stage of every file through a `Progress` callback
(`Started`, `Prepared`, `Transcribed`, `Failed`, `Cancelled`) and stops on a `CancelToken`. A
cancel kills and reaps the whisper child, so no orphan process survives it, and the prepared WAV
and the JSON whisper writes beside it are removed on success, on failure and on cancel.

Whisper is now invoked with `-ojf` as well as `-oj`, so the JSON carries the per-token offsets the
word timings are read from. A segment without tokens still parses, with an empty word list.
