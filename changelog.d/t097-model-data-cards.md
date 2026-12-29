---
type: added
---

`MODEL_CARD.md` documents the speech-to-text artefacts this product ships: the pinned
`whisper.cpp` `b5907` binaries for Windows and Linux, the `ggml-base.en.bin` and
`ggml-small.en.bin` models at revision `5359861`, and the `silero_vad.onnx` `v5.1.2` detector,
each with its SHA-256 from `models/manifest.toml`, its licence, how the fetch verifies it, what it
is used for, its known limits and the fact that transcription runs locally and sends no audio
anywhere.

`DATA_CARD.md` documents the classifier this product consumes from `ttucs` `0.3.0` — the `bow`
`0.2.0` weights — at the level `ttucs` publishes: the held-out set of 80 realistic slates, the
published 0.713 top-1 / 0.925 top-5 accuracy, the 412-row golden corpus as a conformance fixture
rather than accuracy evidence, the licences, and an explicit list of what is not published rather
than an estimate. Both cards link to the `ttucs` repository and are listed from `docs/index.md`.
