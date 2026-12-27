---
type: added
---

The queue predicts. A Predict control sends every row that has a transcript and no answer yet
to the classifier, and a row that already has an answer is not asked again.

After a Transcribe run, the queue parses the slate fields first and predicts second, so a
prediction always lands on a parsed slate. A parse reply that arrives after a manual Predict
keeps the answer the table already shows.

The control group above the table is labelled Pipeline, not Transcription, because it now
holds the parse and predict phases too. The predict phase reports its own progress as `N / M
predicted`.
