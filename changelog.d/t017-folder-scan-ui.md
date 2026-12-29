---
type: added
---

The queue has a scan control. Picking a folder scans it for audio, with a recursive toggle that
defaults to on, and every file the scan found becomes a pending row keyed by its absolute path.
Each row is probed for its stream parameters, so the table shows a duration beside the name. A
probe that fails leaves its row without a duration rather than failing the scan, because a header
the decoder cannot read is one row's problem, not the folder's.

The empty and error states name what happened rather than showing a blank table. An empty folder,
a filter that matches nothing and a scan that never ran read differently, and a scan that skipped
or could not read paths says so: a non-recursive scan of a folder whose audio lives in subfolders
reports no files and one skipped path, and "no audio files" would be wrong there. A failed scan
shows the engine error kind and message with the queue still mounted, and the skipped and
unreadable counts appear beside the table when either is non-zero.

`EngineClient` gains `scanFolder`, `probeFile` and `pickFolder`, and `queue.ts` gains
`rowsFromScan` and `withProbeDuration`. `ReviewRow` gains a required `durationSeconds`.
