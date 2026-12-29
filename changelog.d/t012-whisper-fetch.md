---
type: added
---

`cargo xtask fetch-whisper` and `cargo xtask fetch-model` download the whisper.cpp binary and
the whisper GGML models against the SHA-256 pins in `models/manifest.toml`, which is now
committed. Each artefact is written to a temporary path, checked, and only then moved into the
gitignored `models/` directory; a mismatch is refused with both the expected and the actual
digest and leaves nothing behind. `TTUCS_OFFLINE=1` refuses both tasks before any network call,
and a file already present with the pinned hash is not downloaded again.

The pins are `whisper-bin-x64.zip` and `whisper-bin-ubuntu-x64.tar.gz` from the whisper.cpp
`b5907` release, and `ggml-base.en.bin` and `ggml-small.en.bin` from the `ggerganov/whisper.cpp`
Hugging Face repository at revision `5359861`. `just fetch-whisper` and `just fetch-model` wrap
the two tasks.
