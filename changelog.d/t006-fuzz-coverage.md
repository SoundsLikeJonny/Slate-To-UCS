---
type: added
---

`crates/slate-audio/fuzz` is a libFuzzer target over `slate_audio::parse`, which walks the
RIFF/WAVE, BWF and RF64 chunks, and `cargo xtask fuzz` runs it for 60 s with a one-second
per-input timeout and a 64 MiB single-allocation cap, so a crash, a hang or an oversized
allocation fails the smoke. `cargo xtask coverage` now measures each crate on its own and fails when
`slate-ucs` or `slate-tagger` is below 90% lines, `slate-audio`, `slate-engine` or the workspace
total below 85%, or `xtask` below 70%, printing every measured percentage next to its floor from
`docs/TESTING.md`. The branch floors in that table are not enforced: `cargo llvm-cov` has no
branch metric. The fuzz crate is excluded from the workspace so `cargo test --workspace` does not
build it, and its corpus and crash artefacts stay gitignored.
