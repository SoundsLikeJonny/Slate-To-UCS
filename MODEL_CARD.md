# Model card — speech-to-text

Status: draft, 2026-12-26. Covers the automatic speech recognition (ASR) artefacts this product
ships or fetches, and nothing else. The slate classifier this product consumes is documented
separately in [DATA_CARD.md](DATA_CARD.md).

## What ships

The ASR stack is a native `whisper.cpp` binary plus a GGML Whisper model, both pinned in
[models/manifest.toml](models/manifest.toml). Neither is committed: the pins are, the bytes are
not.

| artefact | version | platform | SHA-256 | licence |
|---|---|---|---|---|
| `whisper-bin-x64.zip` | `b5907` | Windows x86_64 | `ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b` | MIT, as published upstream |
| `whisper-bin-ubuntu-x64.tar.gz` | `b5907` | Linux x86_64 | `a6199027fe5b4239c84171d2bca4c0ff44ec86a515494d5a39b237b212d429bd` | MIT, as published upstream |
| `ggml-base.en.bin` | revision `5359861` | any | `a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002` | MIT, as published upstream |
| `ggml-small.en.bin` | revision `5359861` | any | `c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d` | MIT, as published upstream |

`base.en` is the default at roughly 150 MB; `small.en` is the optional larger model
([docs/PLAN.md](docs/PLAN.md) §4.1). Both are English-only. The model files come from the
`ggerganov/whisper.cpp` Hugging Face repository at revision `5359861`, and the binaries from the
`ggml-org/whisper.cpp` `b5907` release; the full URLs are in the manifest.

The voice activity detector is a separate pinned artefact, `silero_vad.onnx` at `v5.1.2`
(SHA-256 `2623a2953f6ff3d2c1e61740c6cdb7168133479b267dfef114a4a3cc5bdd788f`), MIT as published
upstream. It decides where speech is, not what was said, and an energy-threshold fallback runs
when it is absent.

The licence text for each upstream artefact is not vendored in this repository. The fetch writes
only the artefact, so a redistribution review has to read the licence at the pinned upstream
revision.

## How it is fetched and verified

`cargo xtask fetch-whisper` and `cargo xtask fetch-model` download against the pins above, write
to a temporary path, check the SHA-256, and only then move the file into the gitignored `models/`
directory. A mismatch is refused with both the expected and the actual digest and leaves nothing
behind. `TTUCS_OFFLINE=1` refuses both tasks before any network call, and a file already present
with the pinned hash is not downloaded again. A pin is a review event: a changed upstream hash
fails the fetch until the manifest is updated deliberately.

The model is not bundled by default. It is downloaded once, verified and cached, or supplied in an
optional offline bundle ([docs/PLAN.md](docs/PLAN.md) §8.4).

## What it is used for

Audio is decoded and resampled to 16 kHz mono, segmented, then transcribed by the `whisper.cpp`
binary. The transcript is the only thing that leaves this stage: it is posted to `ttucs serve`
`/predict`, which parses the slate fields and classifies the description. Word timings are kept
for later slate-to-region alignment but are not used for labelling in v1.

The same binary serves the desktop app, the `slate` CLI and the REAPER extension, so all three
surfaces produce the same transcript for the same audio.

## Known limits

- **English only.** `base.en` and `small.en` are the English-only checkpoints. A slate spoken in
  another language is not supported by the shipped models.
- **Slates are short and noisy.** A slate is one or two sentences over room tone, wind or handling
  noise, often at the head or tail of a take. Mis-transcription is common, which is why the
  transcript is editable in the UI and why the editable transcript, not the classifier, is the
  highest-value accuracy lever ([AGENTS.md](AGENTS.md) §1).
- **No accuracy figure is published for this product.** The 0.713 top-1 / 0.925 top-5 figures
  belong to the classifier and are recorded in [DATA_CARD.md](DATA_CARD.md). This repository has
  not measured word error rate on a slate corpus, so none is claimed here.
- **`base.en` trades accuracy for size.** `small.en` is offered for users who prefer the slower,
  larger model; the trade-off has not been measured on slate audio in this repository.
- **GPU builds are optional.** An accelerated `whisper.cpp` build is selected when one is
  installed and the CPU build is the fallback; no GPU is required.

## Privacy

Transcription runs locally in a child process on the user's machine. No audio, path, transcript or
slate text is sent anywhere, and `TTUCS_OFFLINE=1` guarantees zero network access from the engine
and the sidecar. The only network access in the product is the opt-in telemetry endpoint and the
update feed in the app shell, both of which carry aggregate build identifiers and never user
content ([AGENTS.md](AGENTS.md) §6).

## References

- Pins: [models/manifest.toml](models/manifest.toml)
- Audio path and model choice: [docs/PLAN.md](docs/PLAN.md) §4.1
- Offline and telemetry boundary: [AGENTS.md](AGENTS.md) §6
- Classifier this product consumes: [DATA_CARD.md](DATA_CARD.md)
- Upstream engine: [ttucs](https://github.com/SoundsLikeJonny/ttucs)
