---
type: added
---

`slate_audio::scan` walks a folder for audio files and returns a `ScanReport` with the files,
the skipped paths and the directories it could not list. The walk is iterative, capped at
`DEFAULT_MAX_DEPTH` (32) levels below the root, and returns files sorted by path so two scans of an
unchanged folder agree. A file is accepted only when its extension is in `AUDIO_EXTENSIONS`
(case-insensitive) and its first twelve bytes match a known container, so a text file renamed to
`.wav` is rejected before it reaches the decoder. Hidden and system entries are skipped, symlinks
are not followed unless `ScanOptions::with_follow_symlinks(true)` is set, and a followed loop is
reported as `SkipReason::SymlinkLoop` instead of walking forever. An unreadable directory is
recorded in `ScanReport::unreadable` and the walk continues, so one bad folder does not lose the
rest of a session. A root that is missing or is not a directory returns the new
`AudioError::NotADirectory`.
