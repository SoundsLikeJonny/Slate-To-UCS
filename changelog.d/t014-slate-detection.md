---
type: added
---

`slate-audio` now finds the slate in a take. `segment` cuts the samples into candidate regions
and ranks them by position in the take, duration and speech density, returning `SlateRegion`
values with the score and a `RankReason` of `head`, `tail` or `interior`, best first. A slate
spoken at the head outranks one at the tail, and both outrank speech in the middle, because a
recordist announces a take at one end or the other.

Frame probabilities come from a `VoiceDetector`. `EnergyDetector` is the default: it maps frame
RMS in dBFS onto a probability through a configurable window, needs no model file, no runtime and
no network, and is a pure function of the samples, so an offline run and a test reproduce it
exactly. The Silero VAD path is behind the `silero` feature, off by default, and takes an
injected `SileroSession` so this crate still links no ONNX runtime; `read_model` reads the pinned
bytes and the caller checks them.

`models/manifest.toml` now pins `silero_vad.onnx` from the Silero `v5.1.2` release with its
SHA-256, beside the whisper pins. The model is not downloaded and not committed.
