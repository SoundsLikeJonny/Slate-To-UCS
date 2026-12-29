---
type: added
---

The inspector's transcript is now editable. Saving with the button or Ctrl/Cmd+Enter re-predicts
that one row through the existing batching path, so one edit is one `/predict` request, and the
row is updated in place. `e` focuses the editor, Escape reverts the draft and blurs, and a failed
re-predict shows a clearable alert with a retry that keeps the edit.

An edit typed while a save is still in flight is kept, and Escape reverts the draft and discards a
reply that has not landed yet. The request is not aborted; its reply is dropped, so it cannot
overwrite the draft or the row the user is looking at. An override clicked while a save is in
flight survives that reply.

The inspector also shows the parsed slate fields `/parse` extracted, with an em dash for a field
the slate did not carry. Those fields stay in the UI and never reach the classifier.
