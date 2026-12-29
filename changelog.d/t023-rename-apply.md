---
type: added
---

The rename preview gains an apply control, a journal and a one-click undo. Apply sends the
rows the preview planned to the shell's `rename_apply` route, with a `created` stamp in the
`YYYY-MM-DDTHH:MM:SSZ` shape the CLI writes, so a journal from the app and a journal from the
CLI sort together.

The tagger re-plans against the folder as it is now, so a file that appeared since the preview
blocks its row instead of being overwritten. After an apply the panel reports how many files
were renamed and how many were blocked, and names each blocked row with its reason. A failure
partway is reported as a stop partway, never as success and never as a total failure, because
the reply carries no count when it fails.

Undo uses the journal path the apply returned and reports how many names were restored and how
many were already back, so a second undo says there was nothing left to restore instead of
erroring. A refused overwrite and a blocked undo each carry their own sentence rather than a
generic failure.

A name that contains a folder is refused unless the recordist ticks the subfolder opt-in, which
is off by default and visible beside the apply control.
