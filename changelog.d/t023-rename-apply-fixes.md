---
type: fixed
---

A failed rename call now keeps its own error kind instead of being reported as a generic shell
failure. `rename`, `export` and `transcribe` are named kinds, so the panel shows the tagger's
message and the refusal sentence rather than a bare transport error.
