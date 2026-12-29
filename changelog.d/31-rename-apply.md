---
type: added
---

The rename preview gains an apply control, a journal and a one-click undo. Apply sends the
rows the preview planned to the shell's `rename_apply` route, with a `created` stamp in the
`YYYY-MM-DDTHH:MM:SSZ` shape the CLI writes, so a journal from the app and a journal from the
CLI sort together.

The tagger re-plans against the folder as it is now, so a file that appeared since the preview
blocks its row instead of being overwritten. After an apply the panel reports how many files
were renamed and how many were blocked, and names each blocked row with its reason. The blocked
list is captured at apply time and labelled "Blocked in the preview", so a later keystroke
cannot rewrite it under the result. A failure partway is reported as a stop partway, never as
success and never as a total failure, because the reply carries no count when it fails.

Undo uses the journal path the apply returned and reports how many names were restored and how
many were already back, so a second undo says there was nothing left to restore instead of
erroring. A refused overwrite and a blocked undo each carry their own sentence rather than a
generic failure. A blocked undo says the undo stopped partway, because the journal is walked in
reverse and every entry before the blocked one was already renamed back.

A refused apply that renames nothing, and an empty plan, write no journal file. The journal is
written with the first rename and rewritten after each later one, so a crash can leave the newest
rename out of the journal. The journal is rewritten through a temporary sibling and renamed into
place, so a crash during a rewrite leaves the previous journal readable and undo still works.

A source name that is not valid UTF-8 is blocked at plan time with the skip `non_utf8_name`, so
the file is never renamed and a later undo cannot report a restore that did not happen. A source
path with no final component is blocked with the skip `no_file_name`, which names its own problem
instead of reporting a UTF-8 failure.

A name that contains a folder is refused unless the recordist ticks the subfolder opt-in, which
is off by default and visible beside the apply control.

After an apply or a failed apply, "Plan again" and "Try again" clear the recorded request and
plan the same rows afresh, so a second batch does not need a screen change.
