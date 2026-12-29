---
type: added
---

The queue transcribes. A Transcribe control runs every pending row through the engine one at a
time in queue order, a Cancel control stops the run after the row in flight, and a Retry failed
control re-runs only the rows that failed. A row that finished before a late cancel keeps its
transcript, and the run reports a cancel only when a pending row was left behind.

Each row shows its own progress line, and the status bar counts how many rows are past pending,
so a long queue says where it is rather than only that it is busy. Cancellation is best-effort:
a cancel the engine refuses or cannot answer leaves the panel usable instead of rejecting the run.

The shell gains the `cancel_transcribe` IPC command, which posts to `/transcribe/cancel` and
reports whether a run was in flight for that path. `EngineClient` gains `cancelTranscribe`, and
`queue.ts` gains `transcribeQueue`, `applyTranscript`, `failRow` and `transcriptionProgress`.
