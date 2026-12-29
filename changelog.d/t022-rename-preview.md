---
type: added
---

The workspace gains a rename preview under the export panel. It builds a UCS name for every
predicted row from the settings-derived creator, source and template, and shows the old name
beside the new one with the changed part marked.

The preview is a dry run. It plans through the shell's `rename_plan` route, which reaches the
tagger's planner, and it has no apply control: apply, the journal and undo are T023.

Each row has an include checkbox and an editable name that revalidates as it is typed. A name
is built from the CatID the row stands on, so an override is honoured, and it keeps the source
file's extension. The summary counts the rows the plan would rename and the rows it would
block, and groups the blocked rows by skip identifier: a name that already exists, two rows
that want the same name, an invalid or reserved name, a name over the length limit, and the
other skip reasons the tagger reports. A blocked row carries a text label as well as a colour,
so the state does not rest on colour alone.

A row with neither a prediction nor an override is not listed, and the panel says how many were
left out. A queue that spans more than one folder cannot be planned as one rename, and the
panel says so instead of writing every name into the first folder.
