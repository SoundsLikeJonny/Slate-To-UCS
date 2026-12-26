---
type: fixed
---

Fix the three failures the second CI run reported on the plan branch.

- `extension_match_is_case_insensitive` wrote `TAKE.WAV`, `take.Wav` and `take.wav` into one
  directory, which collide into a single file on a case-insensitive filesystem such as macOS APFS,
  so the scan found one file instead of three. The three names now differ in the stem as well as
  the extension, which still proves case-insensitive extension matching on every platform.
- `slate-cli` failed `clippy -D warnings` on Windows with `config` and `write_wav` never used,
  because the tests that call them are now `#[cfg(unix)]`. Both helpers carry the same gate.
- The desktop shell has its own lockfile at `apps/desktop/src-tauri/Cargo.lock`, which still pinned
  `serde` 1.0.229 and `serde_json` 1.0.154 and so still failed `cargo deny check advisories`.
  Updated to `serde` 1.0.230 and `serde_json` 1.0.157.
- `process::tests::dropping_the_handle_kills_the_process` was flaky with `ETXTBSY` and used a fixed
  three-second sleep. It now writes its script through a child `sh`, as the `slate-cli` helpers do,
  and polls for the child to be reaped against a deadline instead of sleeping.
- `crates/slate-cli/tests/scan.rs` still failed `clippy -D warnings` on Windows: eight helpers and
  six imports are used only by the `#[cfg(unix)]` tests. Every one of them now carries the same
  gate, so the file compiles clean on both platforms. Verified with
  `cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings`.
- `scan::tests::skips_hidden_files_and_directories` failed on Windows: `is_hidden_or_system` checked
  only the `FILE_ATTRIBUTE_HIDDEN` and `FILE_ATTRIBUTE_SYSTEM` bits, and Windows does not set either
  for a dot-prefixed name, so `.hidden.wav` and `.cache/` were scanned. The Windows branch now
  checks the leading dot as well as the attributes, and `a_leading_dot_is_hidden_on_every_platform`
  covers the predicate directly so the divergence is caught on Linux too.
- `cmd::doctor::tests::the_whisper_lines_name_an_accelerated_build_when_one_is_found` failed on
  Windows: it compared against a hardcoded `/opt/whisper/whisper-cli-metal`, but the line is built
  with `Path::join`, which yields a backslash separator there. The expectation is now built with
  `Path::join` too, so it matches on every platform.

- `slate-audio` scanned directories in `read_dir` order through a LIFO stack, so which of two
  paths was reported as the symlink loop depended on the filesystem. The walk now sorts each
  directory's entries by name and visits them through a FIFO queue, so a scan is deterministic on
  every platform. `following_a_link_to_a_visited_directory_does_not_duplicate_files` failed on
  Linux CI and passed locally for exactly this reason.
- `slate-cli` did not compile its tests on Windows: `missing_whisper` was gated `#[cfg(unix)]`
  while two callers were not, and the integration test helper called `Permissions::set_mode`. The
  helper is now platform-independent and the POSIX-only integration helpers and their tests are
  gated `#[cfg(unix)]`.
- `serde` 1.0.229 and `serde_json` 1.0.154 carried RUSTSEC-2026-0649, RUSTSEC-2026-0650 and
  RUSTSEC-2026-0659, and the `serde` crates were yanked. Updated to `serde` 1.0.230 and
  `serde_json` 1.0.157; `cargo deny check advisories` now reports `advisories ok`.
