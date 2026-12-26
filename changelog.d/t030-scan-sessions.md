---
type: added
---

`slate scan` now persists the transcript and the prediction for every file in its state document,
so a cancelled or closed run resumes without transcribing or predicting an unchanged file again.
The cache is keyed on path, modification time, size and the whisper model, so a changed file or a
changed model re-runs. `--clear-cache` removes the state for a folder. The state document is now
version 2, and a version 1 document is refused with a clear message rather than resumed against a
model it was not written with.
