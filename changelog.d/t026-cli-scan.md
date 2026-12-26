---
type: added
---

`slate scan <dir>` walks a folder, transcribes every audio file, predicts a CatID and prints a
plan as a table, as `--json` or as `--csv`, with `--creator` and `--source` filling the ID blocks
of the planned filename and `--limit` capping a run. `--resume` skips every file the output
already records, keyed on path and modification time, through a versioned `*.state.json` file.
Exit codes are 0 for a complete run, 1 for a user error, 2 when the engine or whisper is
unavailable and 3 when at least one file failed, and all four are documented in `slate scan
--help`.
