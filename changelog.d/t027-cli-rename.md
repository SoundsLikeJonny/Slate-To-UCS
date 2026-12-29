---
type: added
---

`slate rename <dir> --plan <file>` applies the names a `slate scan` plan predicted. A dry run is
the default and prints every row with the name it would get; `--apply` writes a
`slate-undo-<timestamp>.json` journal before the first rename and then renames; `--undo <journal>`
restores the original names in reverse order. `--copy-to <dir>` copies the renamed files into
another folder and leaves the originals in place, `--recursive` includes files in subdirectories,
and `--json` prints the same facts machine-readably. An existing file is never overwritten: a
collision, an unchanged name or a row the scan failed is reported and skipped, and the rest of the
folder still moves. Exit codes are 0 when every row was renamed or would be, 1 for a user error and
3 when at least one row was skipped, blocked or failed, all documented in `slate rename --help`.
